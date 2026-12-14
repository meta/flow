/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use dupe::Dupe;
use dupe::IterDupedExt;
use dupe::OptionDupedExt;
use flow_aloc::ALoc;
use flow_common::name_utils;
use flow_common::polarity::Polarity;
use flow_common::reason::Name;
use flow_common::reason::Reason;
use flow_common::reason::VirtualReasonDesc;
use flow_typing_context::Context;
use flow_typing_errors::error_message::ECannotSpreadIndexerOnRightData;
use flow_typing_errors::error_message::ECannotSpreadInterfaceData;
use flow_typing_errors::error_message::EDuplicateComponentPropData;
use flow_typing_errors::error_message::EExponentialSpreadData;
use flow_typing_errors::error_message::EInexactMayOverwriteIndexerData;
use flow_typing_errors::error_message::EInvalidObjectKitData;
use flow_typing_errors::error_message::EUnableToSpreadData;
use flow_typing_errors::error_message::EUnsupportedExactData;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::error_message::RecordErrorKind;
use flow_typing_errors::intermediate_error_types;
use flow_typing_errors::intermediate_error_types::ExponentialSpreadOperandGroup;
use flow_typing_errors::intermediate_error_types::LowerRequirement;
use flow_typing_errors::intermediate_error_types::RecordBannedTypeUtilOp;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::flow_js_utils::SpeculativeError;
use flow_typing_flow_common::obj_type;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_spread_cache::LowerBound;
use flow_typing_spread_cache::LowerBoundGroup;
use flow_typing_type::type_::AnySource;
use flow_typing_type::type_::ArrType;
use flow_typing_type::type_::ArrayATData;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::Destructor;
use flow_typing_type::type_::DictType;
use flow_typing_type::type_::FieldData;
use flow_typing_type::type_::Flags;
use flow_typing_type::type_::FunCallData;
use flow_typing_type::type_::FunCallMethodData;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::InstType;
use flow_typing_type::type_::InstTypeInner;
use flow_typing_type::type_::InstanceKind;
use flow_typing_type::type_::InstanceT;
use flow_typing_type::type_::InstanceTInner;
use flow_typing_type::type_::Literal;
use flow_typing_type::type_::MappedTypeFlags;
use flow_typing_type::type_::MappedTypeOptionality;
use flow_typing_type::type_::MappedTypeVariance;
use flow_typing_type::type_::NominalType;
use flow_typing_type::type_::NominalTypeInner;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::ObjLiteral;
use flow_typing_type::type_::Property;
use flow_typing_type::type_::PropertyInner;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::ReactDro;
use flow_typing_type::type_::SlicedInterfaceNamedKind;
use flow_typing_type::type_::SlicedInterfaceOp;
use flow_typing_type::type_::SlicedInterfaceOrigin;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::TupleATData;
use flow_typing_type::type_::TupleElement;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeApplicationTarget;
use flow_typing_type::type_::TypeDestructorT;
use flow_typing_type::type_::TypeDestructorTInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::TypeofApplicationData;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::VirtualRootUseOp;
use flow_typing_type::type_::any_t;
use flow_typing_type::type_::empty_t;
use flow_typing_type::type_::eval;
use flow_typing_type::type_::inter_rep;
use flow_typing_type::type_::mk_objecttype_with_strictness;
use flow_typing_type::type_::nominal;
use flow_typing_type::type_::object;
use flow_typing_type::type_::object::ObjectToolObjectMapData;
use flow_typing_type::type_::object::ObjectToolReactConfigData;
use flow_typing_type::type_::properties;
use flow_typing_type::type_::property;
use flow_typing_type::type_::root_of_use_op;
use flow_typing_type::type_::str_module_t;
use flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT;
use flow_typing_type::type_::union_rep;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_::void;
use flow_typing_type::type_util;
use vec1::Vec1;

fn sliced_interface_source(inst: &InstType) -> Option<Rc<SlicedInterfaceOrigin>> {
    if let Some(origin) = &inst.sliced_origin {
        return Some(origin.dupe());
    }
    if inst.class_id != flow_aloc::ALocId::none()
        && let Some(class_name) = &inst.class_name
    {
        let kind = match &inst.inst_kind {
            InstanceKind::ClassKind => SlicedInterfaceNamedKind::Class,
            InstanceKind::InterfaceKind { inline: false, .. } => {
                SlicedInterfaceNamedKind::Interface
            }
            InstanceKind::RecordKind { .. } => SlicedInterfaceNamedKind::Record,
            InstanceKind::InterfaceKind { inline: true, .. } => return None,
        };
        return Some(Rc::new(SlicedInterfaceOrigin::Named {
            class_id: inst.class_id.dupe(),
            class_name: class_name.dupe(),
            kind,
            type_args: inst.type_args.dupe(),
        }));
    }
    None
}

pub fn mk_object_type<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    wrap_on_exact_obj: bool,
    invalidate_aliases: bool,
    interface: Option<(Type, InstType)>,
    kind: flow_common::subst_name::OpKind,
    flags: &Flags,
    call: Option<i32>,
    id: properties::Id,
    proto: Type,
    generics: object::GenericSpreadId,
    strictness_kind: TypeStrictnessKind,
    literal: ObjLiteral,
) -> Type {
    let reason = if invalidate_aliases {
        reason
            .dupe()
            .update_desc(|d| d.map(VirtualReasonDesc::invalidate_rtype_alias))
    } else {
        reason.dupe()
    };
    let t = match interface {
        Some((static_, inst)) => {
            let inst_dicts: Rc<[_]> = obj_type::get_dicts(&flags.obj_kind).into();
            // The slice of an interface or of a TypeScript class already includes its proto props.
            let proto_props = match inst.inst_kind {
                InstanceKind::InterfaceKind { .. } => {
                    cx.generate_property_map(properties::PropertiesMap::new())
                }
                InstanceKind::ClassKind if inst.strictness_kind.is_typescript_loose() => {
                    cx.generate_property_map(properties::PropertiesMap::new())
                }
                _ => inst.proto_props.dupe(),
            };
            let sliced_origin =
                match kind {
                    flow_common::subst_name::OpKind::ReadOnly => sliced_interface_source(&inst)
                        .map(|inner| {
                            Rc::new(SlicedInterfaceOrigin::Utility {
                                op: SlicedInterfaceOp::ReadOnly,
                                inner,
                            })
                        }),
                    flow_common::subst_name::OpKind::Partial => {
                        sliced_interface_source(&inst).map(|inner| {
                            Rc::new(SlicedInterfaceOrigin::Utility {
                                op: SlicedInterfaceOp::Partial,
                                inner,
                            })
                        })
                    }
                    flow_common::subst_name::OpKind::Required => sliced_interface_source(&inst)
                        .map(|inner| {
                            Rc::new(SlicedInterfaceOrigin::Utility {
                                op: SlicedInterfaceOp::Required,
                                inner,
                            })
                        }),
                    _ => None,
                };
            let inst = InstType::new(InstTypeInner {
                own_props: id,
                proto_props,
                inst_dicts,
                class_id: flow_aloc::ALocId::none(),
                class_name: None,
                type_args: Rc::from([]),
                inst_kind: InstanceKind::InterfaceKind {
                    inline: true,
                    reject_primitives: false,
                },
                strictness_kind,
                sliced_origin,
                ..(*inst).clone()
            });
            let reason = reason.dupe().replace_desc(None);
            // Implemented/super interfaces are folded into the property map computed by the slice,
            // so we effectively flatten the hierarchy in the output
            Type::new(TypeInner::DefT(
                reason.dupe(),
                DefT::new(DefTInner::InstanceT(Rc::new(InstanceT::new(
                    InstanceTInner {
                        inst,
                        static_,
                        super_: Type::new(TypeInner::ObjProtoT(reason)),
                        implements: Rc::from([]),
                    },
                )))),
            ))
        }
        None => {
            let t = Type::new(TypeInner::DefT(
                reason.dupe(),
                DefT::new(DefTInner::ObjT(Rc::new(mk_objecttype_with_strictness(
                    Some(flags.clone()),
                    call,
                    id,
                    proto,
                    strictness_kind,
                    literal,
                )))),
            ));
            if wrap_on_exact_obj && obj_type::is_exact(&flags.obj_kind) {
                if flow_js_utils::tvar_visitors::has_placeholders(cx, &t) {
                    t
                } else {
                    let r = type_util::reason_of_t(&t);
                    flow_typing_tvar::mk_fully_resolved(cx, r.dupe(), t)
                }
            } else {
                t
            }
        }
    };
    wrap_generics(reason, kind, generics, t)
}

/// `t` with the bound of its innermost generic replaced by `bound`: `bound` seen through the
/// generics `t` is known through, or `bound` itself when `t` is not a generic.
fn with_innermost_bound(t: &Type, bound: Type) -> Type {
    match t.deref() {
        TypeInner::GenericT(data) => Type::new(TypeInner::GenericT(Box::new(GenericTData {
            bound: with_innermost_bound(&data.bound, bound),
            ..(**data).clone()
        }))),
        _ => bound,
    }
}

/// Wraps `t`, the result of `kind`, to remember the generics spread into it.
fn wrap_generics(
    reason: Reason,
    kind: flow_common::subst_name::OpKind,
    generics: object::GenericSpreadId,
    t: Type,
) -> Type {
    let Some(id) = flow_typing_generics::GenericId::make_op_id(kind, generics) else {
        return t;
    };
    match kind {
        flow_common::subst_name::OpKind::CreateElement
        | flow_common::subst_name::OpKind::CheckConfig
        | flow_common::subst_name::OpKind::MakeExact
        | flow_common::subst_name::OpKind::ReadOnly
        | flow_common::subst_name::OpKind::ReactConfig
        | flow_common::subst_name::OpKind::Keys
        | flow_common::subst_name::OpKind::Spread => {
            Type::new(TypeInner::GenericT(Box::new(GenericTData {
                bound: t,
                reason,
                id: id.clone(),
                name: id.subst_name(),
                no_infer: false,
            })))
        }
        flow_common::subst_name::OpKind::MappedObject
        | flow_common::subst_name::OpKind::MappedArray
        | flow_common::subst_name::OpKind::Partial
        | flow_common::subst_name::OpKind::Required => {
            let name = id.subst_name();
            Type::new(TypeInner::NominalT {
                reason: reason.dupe(),
                nominal_type: Rc::new(NominalType::new(NominalTypeInner {
                    nominal_id: nominal::Id::StuckEval(
                        nominal::StuckEvalKind::StuckEvalForGenericallyMappedObject(Box::new(
                            id.clone(),
                        )),
                    ),
                    underlying_t: nominal::UnderlyingT::FullyOpaque,
                    lower_t: None,
                    upper_t: Some(t.dupe()),
                    nominal_type_args: vec![(name, reason, t, Some(Polarity::Neutral))].into(),
                })),
            })
        }
    }
}

/// The object type a resolved slice stands for, so errors can print it.
fn object_type_of_slice<'cx>(cx: &mut Context<'cx>, slice: &object::Slice) -> Type {
    let object::Slice {
        reason,
        strictness_kind,
        props,
        flags,
        frozen: _,
        generics,
        interface,
        literal,
        exact_object_type: _,
    } = slice;
    if let Some((static_, inst)) = interface
        && let Some(origin) = sliced_interface_source(inst)
    {
        let inst = InstType::new(InstTypeInner {
            class_id: flow_aloc::ALocId::none(),
            class_name: None,
            type_args: Rc::from([]),
            inst_kind: InstanceKind::InterfaceKind {
                inline: true,
                reject_primitives: false,
            },
            sliced_origin: Some(origin),
            ..(**inst).clone()
        });
        let t = Type::new(TypeInner::DefT(
            reason.dupe(),
            DefT::new(DefTInner::InstanceT(Rc::new(InstanceT::new(
                InstanceTInner {
                    inst,
                    static_: static_.dupe(),
                    super_: Type::new(TypeInner::ObjProtoT(reason.dupe())),
                    implements: Rc::from([]),
                },
            )))),
        ));
        return wrap_generics(
            reason.dupe(),
            flow_common::subst_name::OpKind::Spread,
            generics.clone(),
            t,
        );
    }
    let id = cx.generate_property_map(props.clone());
    mk_object_type(
        cx,
        reason,
        false,
        false,
        interface.clone(),
        flow_common::subst_name::OpKind::Spread,
        flags,
        None,
        id,
        Type::new(TypeInner::ObjProtoT(reason.dupe())),
        generics.clone(),
        *strictness_kind,
        *literal,
    )
}

pub fn type_optionality(prop: &Property) -> (Type, bool) {
    match prop.deref() {
        PropertyInner::Field(fd) => (fd.type_.dupe(), fd.optional),
        PropertyInner::Method {
            type_, optional, ..
        } => (type_.dupe(), *optional),
        _ => (property::type_(prop).dupe(), false),
    }
}

pub fn merge_dro(a: Option<ReactDro>, b: Option<ReactDro>) -> Option<ReactDro> {
    match (a, b) {
        (Some(x), Some(_)) => Some(x),
        _ => None,
    }
}

// Shared Object Kit Utilities

pub fn mk_slice_prop(
    key_loc: Option<ALoc>,
    type_: Type,
    polarity: Polarity,
    is_method: bool,
    optional: bool,
) -> Property {
    if is_method {
        Property::new(PropertyInner::Method {
            key_loc,
            type_,
            optional,
            writable: Polarity::compat(polarity, Polarity::Negative),
        })
    } else {
        Property::new(PropertyInner::Field(FieldData {
            preferred_def_locs: None,
            key_loc,
            type_,
            polarity,
            optional,
        }))
    }
}

pub fn read_prop(r: &Reason, _flags: &Flags, _x: &Name, p: &Property) -> Property {
    // Extract the read-side type (Mixed if absent — write-only Field, Set-only GetSet)
    // and project into a slice-shape Field/Method.
    match p.deref() {
        PropertyInner::Field(fd) => {
            let is_readable_field = fd.preferred_def_locs.is_none()
                && Polarity::compat(fd.polarity, Polarity::Positive);
            if is_readable_field {
                return p.dupe();
            }
        }
        PropertyInner::Method { .. } => return p.dupe(),
        _ => {}
    }
    let (t, optional) = property::read_slot_of_property_type(&property::property_type(p))
        .unwrap_or_else(|| {
            let reason = r.dupe().replace_desc(None);
            (flow_typing_type::type_::mixed_t::make(reason), false)
        });
    mk_slice_prop(
        property::first_loc(p),
        t,
        property::polarity(p),
        property::is_method(p),
        optional,
    )
}

pub fn read_dict(r: &Reason, dict: &DictType) -> Type {
    if Polarity::compat(dict.dict_polarity, Polarity::Positive) {
        dict.value.dupe()
    } else {
        let reason = r.dupe().replace_desc(None);
        flow_typing_type::type_::mixed_t::make(reason)
    }
}

fn object_tool_dict_polarity_override(tool: &object::Tool) -> Option<Polarity> {
    match tool {
        object::Tool::MakeExact
        | object::Tool::ReadOnly
        | object::Tool::Partial
        | object::Tool::Required
        | object::Tool::Rest(deref!((object::rest::MergeMode::Omit, _)))
        | object::Tool::ObjectRep
        | object::Tool::ObjectMap(_) => None,
        object::Tool::Spread(_)
        | object::Tool::SpreadOperand(_)
        | object::Tool::Rest(deref!((object::rest::MergeMode::SpreadReversal, _)))
        | object::Tool::ReactConfig(_)
        | object::Tool::ReactCheckComponentConfig { .. } => Some(Polarity::Neutral),
    }
}

/// The object type operations that map over every member of their operand, as mapped types do.
/// Spreads and the other rests copy only own properties.
fn is_type_operation(tool: &object::Tool) -> bool {
    matches!(
        tool,
        object::Tool::MakeExact
            | object::Tool::ReadOnly
            | object::Tool::Partial
            | object::Tool::Required
            | object::Tool::Rest(deref!((object::rest::MergeMode::Omit, _)))
            | object::Tool::ObjectRep
            | object::Tool::ObjectMap(_)
    )
}

/// The operations that are homomorphic mapped types in TypeScript (`Readonly`, `Partial`,
/// `Required` and `{[K in keyof T]: ...}`), with the generic operation each records.
fn homomorphic_mapping_op_kind(tool: &object::Tool) -> Option<flow_common::subst_name::OpKind> {
    match tool {
        object::Tool::ReadOnly => Some(flow_common::subst_name::OpKind::ReadOnly),
        object::Tool::Partial => Some(flow_common::subst_name::OpKind::Partial),
        object::Tool::Required => Some(flow_common::subst_name::OpKind::Required),
        object::Tool::ObjectMap(
            deref!(ObjectToolObjectMapData {
                selected_keys_opt: None,
                ..
            }),
        ) => Some(flow_common::subst_name::OpKind::MappedObject),
        _ => None,
    }
}

/// The types a homomorphic mapped type gives back unchanged in TypeScript.
fn is_primitive(t: &Type) -> bool {
    match t.deref() {
        TypeInner::DefT(_, def_t) => matches!(
            def_t.deref(),
            DefTInner::NumGeneralT(_)
                | DefTInner::StrGeneralT(_)
                | DefTInner::BoolGeneralT
                | DefTInner::BigIntGeneralT(_)
                | DefTInner::SingletonNumT { .. }
                | DefTInner::SingletonStrT { .. }
                | DefTInner::SingletonBoolT { .. }
                | DefTInner::SingletonBigIntT { .. }
                | DefTInner::NumericStrKeyT(_)
                | DefTInner::SymbolT
                | DefTInner::UniqueSymbolT(_)
                | DefTInner::EnumValueT(_)
                | DefTInner::NullT(_)
                | DefTInner::VoidT(_)
                | DefTInner::TsVoidT
        ),
        TypeInner::TemplateLiteralT { .. } | TypeInner::StringMappingT { .. } => true,
        _ => false,
    }
}

/// Spreading a record is allowed; every other object type operation on a record is banned.
fn record_banned_type_util_op(tool: &object::Tool) -> Option<RecordBannedTypeUtilOp> {
    match tool {
        object::Tool::Spread(_) | object::Tool::SpreadOperand(_) => None,
        object::Tool::MakeExact => Some(RecordBannedTypeUtilOp::Exact),
        object::Tool::ReadOnly => Some(RecordBannedTypeUtilOp::ReadOnly),
        object::Tool::Partial => Some(RecordBannedTypeUtilOp::Partial),
        object::Tool::Required => Some(RecordBannedTypeUtilOp::Required),
        object::Tool::Rest(deref!((object::rest::MergeMode::Omit, _))) => {
            Some(RecordBannedTypeUtilOp::Omit)
        }
        object::Tool::Rest(deref!((object::rest::MergeMode::SpreadReversal, _))) => {
            Some(RecordBannedTypeUtilOp::Rest)
        }
        object::Tool::ReactConfig(_) | object::Tool::ReactCheckComponentConfig { .. } => {
            Some(RecordBannedTypeUtilOp::ReactConfig)
        }
        object::Tool::ObjectRep => Some(RecordBannedTypeUtilOp::Object),
        object::Tool::ObjectMap(_) => Some(RecordBannedTypeUtilOp::MappedType),
    }
}

pub fn object_slice<'cx>(
    cx: &mut Context<'cx>,
    interface: Option<(Type, InstType)>,
    r: &Reason,
    id: properties::Id,
    flags: &Flags,
    dict_polarity_override: Option<Polarity>,
    frozen: bool,
    generics: object::GenericSpreadId,
    strictness_kind: TypeStrictnessKind,
    literal: ObjLiteral,
) -> object::Slice {
    let props_map = cx.find_props(id);
    let props = props_map.ident_map_with_name(|name, prop| read_prop(r, flags, name, prop));
    let obj_kind = obj_type::map_dicts(
        |dict| DictType {
            dict_name: None,
            key: dict.key.dupe(),
            value: read_dict(r, dict),
            dict_polarity: dict_polarity_override.unwrap_or(dict.dict_polarity),
            entry_loc: if Polarity::compat(dict.dict_polarity, Polarity::Positive) {
                dict.entry_loc.dupe()
            } else {
                None
            },
        },
        flags.obj_kind.clone(),
    );
    let flags = Flags {
        obj_kind,
        ..flags.clone()
    };
    object::Slice {
        reason: r.dupe(),
        strictness_kind,
        props,
        flags,
        frozen,
        generics,
        interface,
        literal,
        exact_object_type: false,
    }
}

/// Key sub-domain check for ObjectKit slices.
pub(crate) fn slice_key_sub(a: &Type, b: &Type) -> bool {
    let Ok(ok) = flow_js_utils::indexer_key_subtype::<std::convert::Infallible>(a, b, |x, y| {
        Ok(flow_js_utils::annot_key_subtype(x, y))
    });
    ok
}

pub(crate) fn slice_keys_overlap(k1: &Type, k2: &Type) -> bool {
    let Ok(ok) =
        flow_js_utils::indexer_keys_may_overlap::<std::convert::Infallible>(k1, k2, |x, y| {
            Ok(flow_js_utils::annot_key_subtype(x, y))
        });
    ok
}

pub(crate) fn matching_dicts_for_name<'a>(
    r: &Reason,
    key: &Name,
    dicts: &'a [DictType],
) -> Vec<&'a DictType> {
    if dicts.is_empty() {
        return Vec::new();
    }
    let key_t = flow_js_utils::type_of_key_name(key.dupe(), r);
    let mut matching: Vec<&DictType> = dicts
        .iter()
        .filter(|d| flow_js_utils::annot_key_subtype(&key_t, &d.key))
        .collect();
    if matching.is_empty() {
        // Fall back to conservative overlap so unresolved key wrappers (`OpenT`/`AnnotT`/`EvalT`)
        // are not dropped while genuinely disjoint indexers (e.g. `[number]` for `"foo"`) are still
        // skipped.
        matching = dicts
            .iter()
            .filter(|d| slice_keys_overlap(&key_t, &d.key))
            .collect();
    }
    let Ok(specific) =
        flow_js_utils::most_specific_dicts::<std::convert::Infallible>(matching, |a, b| {
            Ok(flow_js_utils::annot_key_subtype(a, b))
        });
    specific
}

/// Whether `ds1[i]` and `ds2[j]` overlap without either side being shadowed on the other's key
/// by a strictly more specific sibling indexer.
fn dicts_interact(ds1: &[DictType], i: usize, ds2: &[DictType], j: usize) -> bool {
    let (k1, k2) = (&ds1[i].key, &ds2[j].key);
    if !slice_keys_overlap(k1, k2) {
        return false;
    }
    let shadowed = |ds: &[DictType], idx: usize, target: &Type| {
        let dk = &ds[idx].key;
        ds.iter().enumerate().any(|(other_idx, other)| {
            other_idx != idx
                && slice_key_sub(&other.key, dk)
                && !slice_key_sub(dk, &other.key)
                && slice_key_sub(target, &other.key)
        })
    };
    !shadowed(ds1, i, k2) && !shadowed(ds2, j, k1)
}

pub(crate) fn most_specific_covering<'a>(
    cx: &mut Context<'_>,
    env: &FlowJsEnv,
    key: &Type,
    ds: &'a [DictType],
) -> Vec<&'a DictType> {
    let cov: Vec<&DictType> = ds
        .iter()
        .filter(|d| slice_keys_equiv(cx, env, key, &d.key) || slice_key_sub(key, &d.key))
        .collect();
    let Ok(spec) = flow_js_utils::most_specific_dicts::<std::convert::Infallible>(cov, |a, b| {
        Ok(slice_key_sub(a, b))
    });
    spec
}

/// Check whether two indexer keys are equivalent in `ObjectKit` (without `number -> string`
/// coercion so `string | number` is not conflated with `string`).
pub(crate) fn slice_keys_equiv(
    cx: &mut Context<'_>,
    env: &FlowJsEnv,
    k1: &Type,
    k2: &Type,
) -> bool {
    flow_typing_flow_common::concrete_type_eq::eq_with_env(cx, env, k1, k2)
        || (flow_js_utils::annot_key_subtype(k1, k2) && flow_js_utils::annot_key_subtype(k2, k1))
}

/// Reading several matching indexers gives the intersection of their values.
fn read_dicts(r: &Reason, dicts: &[&DictType]) -> Option<Type> {
    match dicts {
        [] => None,
        [d] => Some(read_dict(r, d)),
        [d0, d1, rest @ ..] => Some(Type::new(TypeInner::IntersectionT(
            r.dupe(),
            inter_rep::make(
                read_dict(r, d0),
                read_dict(r, d1),
                rest.iter().map(|d| read_dict(r, d)).collect(),
            ),
        ))),
    }
}

pub fn spread_dict_prop_for_name(r: &Reason, key: &Name, dicts: &[DictType]) -> Option<Property> {
    let key_t = flow_js_utils::type_of_key_name(key.dupe(), r);
    let mut definite = Vec::new();
    let mut possible = Vec::new();
    for d in dicts {
        if flow_js_utils::annot_key_subtype(&key_t, &d.key) {
            definite.push(d);
        } else if slice_keys_overlap(&key_t, &d.key) {
            possible.push(d);
        }
    }
    let Ok(definite) =
        flow_js_utils::most_specific_dicts::<std::convert::Infallible>(definite, |a, b| {
            Ok(slice_key_sub(a, b))
        });
    let possible: Vec<&DictType> = possible
        .into_iter()
        .filter(|p| {
            !definite
                .iter()
                .any(|d| slice_key_sub(&d.key, &p.key) && !slice_key_sub(&p.key, &d.key))
        })
        .collect();
    let first_key = definite
        .first()
        .or_else(|| possible.first())
        .map(|d| type_util::loc_of_t(&d.key).dupe())?;
    let candidates = read_dicts(r, &definite)
        .into_iter()
        .chain(possible.iter().map(|d| read_dict(r, d)))
        .collect();
    let value = type_util::union_of_ts(r.dupe(), candidates, None);
    Some(mk_slice_prop(
        Some(first_key),
        value,
        Polarity::Neutral,
        false,
        true,
    ))
}

// Treat dictionaries as optional, own properties. Dictionary reads should
// be exact. TODO: Forbid writes to indexers through the photo chain.
// Property accesses which read from dictionaries normally result in a
// non-optional result, but that leads to confusing spread results. For
// example, `p` in `{...{|p:T|},...{[]:U}` should `T|U`, not `U`.
pub fn get_prop<'a>(
    r: &Reason,
    key: &Name,
    p: Option<&'a Property>,
    dicts: &[DictType],
) -> Option<Cow<'a, Property>> {
    match (p, dicts) {
        (Some(p), _) => Some(Cow::Borrowed(p)),
        (None, []) => None,
        (None, dicts) => {
            let specific = matching_dicts_for_name(r, key, dicts);
            let first = *specific.first()?;
            let value = read_dicts(r, &specific)?;
            Some(Cow::Owned(mk_slice_prop(
                Some(type_util::loc_of_t(&first.key).dupe()),
                value,
                Polarity::Neutral,
                false,
                true,
            )))
        }
    }
}

// Lift a pairwise function to a function over a resolved list
pub fn merge<F>(
    mut f: F,
    x0: Vec1<object::Slice>,
    rest: (Vec1<object::Slice>, Vec<Vec1<object::Slice>>),
) -> Vec1<object::Slice>
where
    F: FnMut(&object::Slice, &object::Slice) -> object::Slice,
{
    let mut f_prime = |x0: Vec1<object::Slice>, x1: &Vec1<object::Slice>| -> Vec1<object::Slice> {
        let mut result = Vec::new();
        for slice1 in x1.iter() {
            for slice0 in x0.iter() {
                result.push(f(slice1, slice0));
            }
        }
        Vec1::try_from_vec(result).unwrap()
    };
    let (x1, xs) = rest;
    let mut acc = f_prime(x0, &x1);
    for xi in &xs {
        acc = f_prime(acc, xi);
    }
    acc
}

// Lift a pairwise function that may return an error to a function over a resolved list
// that may return an error, like spread2
pub fn merge_result<A: Clone, B: Clone, F, C>(
    mut f: F,
    conv: C,
    x0: B,
    rest: (B, flow_data_structure_wrapper::list::FlowOcamlList<B>),
) -> Result<Vec1<A>, FlowJsException>
where
    F: FnMut(&A, &A) -> Result<A, FlowJsException>,
    C: Fn(B) -> Vec1<A>,
{
    let mut f_prime = |x0: Vec1<A>, x1: B| -> Result<Vec1<A>, FlowJsException> {
        let x1 = conv(x1);
        let mut all: Vec<A> = Vec::new();
        for slice1 in x1.iter() {
            for x in x0.iter() {
                let slice = f(x, slice1)?;
                all.push(slice);
            }
        }
        // Safe: all inputs non-empty so result is non-empty
        Ok(Vec1::try_from_vec(all).unwrap())
    };
    let (x1, xs) = rest;
    let mut acc = f_prime(conv(x0), x1)?;
    for xi in xs.iter() {
        acc = f_prime(acc, xi.clone())?;
    }
    Ok(acc)
}

fn spread2<'cx>(
    subt_check: &dyn Fn(&mut Context<'cx>, UseOp, &Type, &Type) -> Result<(), FlowJsException>,
    cx: &mut Context<'cx>,
    use_op: &UseOp,
    reason: &Reason,
    allow_inexact: bool,
    literal: ObjLiteral,
    (
        _inline1,
        inexact_slice1,
        slice1 @ object::Slice {
            reason: r1,
            strictness_kind: strictness_kind1,
            props: props1,
            flags: flags1,
            frozen: frozen1,
            generics: generics1,
            interface: _,
            literal: _,
            exact_object_type: exact_object_type1,
        },
    ): &(bool, Option<object::Slice>, object::Slice),
    (
        inline2,
        _inexact_slice2,
        slice2 @ object::Slice {
            reason: r2,
            strictness_kind: strictness_kind2,
            props: props2,
            flags: flags2,
            frozen: frozen2,
            generics: generics2,
            interface: _,
            literal: _,
            exact_object_type: exact_object_type2,
        },
    ): &(bool, Option<object::Slice>, object::Slice),
) -> Result<(bool, Option<object::Slice>, object::Slice), FlowJsException> {
    let exact1 = obj_type::is_exact(&flags1.obj_kind);
    let exact2 = obj_type::is_exact(&flags2.obj_kind);
    let allow_inexact1 = allow_inexact || strictness_kind1.is_typescript_loose();
    let allow_inexact2 = allow_inexact || strictness_kind2.is_typescript_loose();
    let flow_inexact1 = inexact_slice1.as_ref().or_else(|| {
        (matches!(flags1.obj_kind, ObjKind::Inexact) && !allow_inexact1).then_some(slice1)
    });
    let dicts1 = obj_type::get_dicts(&flags1.obj_kind);
    let dicts2 = obj_type::get_dicts(&flags2.obj_kind);
    let dicts = match (dicts1, dicts2) {
        ([], []) => Ok(vec![]),
        ([], ds2) if *inline2 => Ok(ds2.to_vec()),
        ([], ds2) if props1.is_empty() && exact1 => Ok(ds2.to_vec()),
        ([d1], [d2]) if props1.is_empty() => {
            subt_check(cx, use_op.dupe(), &d2.key, &d1.key)?;
            subt_check(cx, use_op.dupe(), &d2.value, &d1.value)?;
            // We take dict1 because we want to use the key from d1
            Ok(vec![d1.dupe()])
        }
        (ds1, ds2) if !ds1.is_empty() && !ds2.is_empty() && props1.is_empty() => {
            let union_lkeys = flow_js_utils::union_of_dict_keys(r1.dupe(), ds1);
            for (d2_idx, d2) in ds2.iter().enumerate() {
                if !slice_key_sub(&d2.key, &union_lkeys) {
                    subt_check(cx, use_op.dupe(), &d2.key, &union_lkeys)?;
                }
                for (d1_idx, d1) in ds1.iter().enumerate() {
                    if dicts_interact(ds1, d1_idx, ds2, d2_idx) {
                        subt_check(cx, use_op.dupe(), &d2.value, &d1.value)?;
                    }
                }
            }
            Ok(ds1.to_vec())
        }
        (_, [d2, ..]) => Err(Box::new(ErrorMessage::ECannotSpreadIndexerOnRight(
            Box::new(ECannotSpreadIndexerOnRightData {
                spread_loc: reason.loc().dupe(),
                object: flow_js_utils::type_reference_with_reason_for_error(
                    &object_type_of_slice(cx, slice2),
                    r2.dupe(),
                ),
                key_loc: type_util::ref_loc_of_t(&d2.key).dupe(),
                key_desc: flow_js_utils::type_or_type_desc_for_error(&d2.key),
                use_op: use_op.dupe(),
            }),
        ))),
        ([d1, ..], []) if !(exact2 || *inline2 || allow_inexact) => Err(Box::new(
            ErrorMessage::EInexactMayOverwriteIndexer(Box::new(EInexactMayOverwriteIndexerData {
                spread_loc: reason.loc().dupe(),
                key_loc: type_util::ref_loc_of_t(&d1.key).dupe(),
                key_desc: flow_js_utils::type_or_type_desc_for_error(&d1.key),
                value_loc: type_util::ref_loc_of_t(&d1.value).dupe(),
                value_desc: flow_js_utils::type_or_type_desc_for_error(&d1.value),
                object2: flow_js_utils::type_reference_with_reason_for_error(
                    &object_type_of_slice(cx, slice2),
                    r2.dupe(),
                ),
                use_op: use_op.dupe(),
            })),
        )),
        (ds1, []) => Ok(ds1.to_vec()),
    };
    let dicts = dicts.map_err(|e| FlowJsException::Speculative(SpeculativeError(e)))?;
    let union = |t1: Type, t2: Type| -> Type {
        Type::new(TypeInner::UnionT(
            reason.dupe(),
            union_rep::make(
                None,
                union_rep::UnionKind::UnknownKind,
                t1,
                t2,
                Rc::from([]),
            ),
        ))
    };
    let merge_props = |t1: &Property, t2: &Property| -> Property {
        let method1 = property::is_method(t1);
        let method2 = property::is_method(t2);
        let is_writable_method =
            |p: &Property| matches!(p.deref(), PropertyInner::Method { writable: true, .. });
        let kl2 = property::first_loc(t2);
        let (t1_inner, opt1) = type_optionality(t1);
        let (t2_inner, opt2) = type_optionality(t2);
        if !opt2 {
            let pol = if method2 && !is_writable_method(t2) {
                Polarity::Positive
            } else {
                Polarity::Neutral
            };
            mk_slice_prop(kl2, t2_inner, pol, method2, false)
        } else if opt1 && opt2 {
            // Since we cannot be sure which is spread, if either
            // are methods we must treat the result as a method
            let pol = if (method1 || method2) && !is_writable_method(t1) && !is_writable_method(t2)
            {
                Polarity::Positive
            } else {
                Polarity::Neutral
            };
            mk_slice_prop(
                None,
                union(t1_inner, t2_inner),
                pol,
                method2 || method1,
                true,
            )
        } else {
            // In this case, we know opt2 is true and opt1 is false
            let pol = if (method1 || method2) && !is_writable_method(t1) && !is_writable_method(t2)
            {
                Polarity::Positive
            } else {
                Polarity::Neutral
            };
            mk_slice_prop(
                None,
                union(t1_inner, t2_inner),
                pol,
                method1 || method2,
                false,
            )
        }
    };
    let props: Result<properties::PropertiesMap, Box<ErrorMessage<ALoc>>> = {
        let mut result: BTreeMap<Name, Property> = BTreeMap::new();
        for (x, p1, p2) in props1.iter_union_rev(props2) {
            let merged = match (p1, p2) {
                (None, None) => None,
                (_, Some(p2)) if *inline2 => Some(p2.dupe()),
                (Some(p1), Some(p2)) => Some(merge_props(p1, p2)),
                (Some(p1), None) => {
                    if exact2 || *inline2 || allow_inexact2 {
                        Some(p1.dupe())
                    } else {
                        return Err(FlowJsException::Speculative(SpeculativeError(Box::new(
                            ErrorMessage::EUnableToSpread(Box::new(EUnableToSpreadData {
                                spread_loc: reason.loc().dupe(),
                                object1: flow_js_utils::type_reference_with_reason_for_error(
                                    &object_type_of_slice(cx, slice1),
                                    r1.dupe(),
                                ),
                                object2: flow_js_utils::type_reference_with_reason_for_error(
                                    &object_type_of_slice(cx, slice2),
                                    r2.dupe(),
                                ),
                                propname: x.dupe(),
                                error_kind:
                                    intermediate_error_types::ExactnessErrorKind::UnexpectedInexact,
                                use_op: use_op.dupe(),
                            })),
                        ))));
                    }
                }
                // For value spreads, an inexact or indexed left-hand slice may contain p2 even
                // though it is not explicitly specified. Type spreads use only the declared shape.
                //
                // If p2 is not optional, then we don't have to worry because it definitely
                // overwrites a property with a matching key on the left.
                //
                // For value spreads where p2 is optional, there are three cases:
                //   1. o1 is Flow-inexact: error, we cannot infer a precise type since o1 might contain p2
                //   2. o1 has an indexer: union p2 with any matching indexer(s) on o1
                //   3. o1 is exact: no problem, we don't need to worry about o1 having the
                //      same property.
                (None, Some(p2)) => {
                    let (_, opt2) = type_optionality(p2);
                    if opt2 {
                        if let Some(inexact_slice) = flow_inexact1 {
                            return Err(FlowJsException::Speculative(SpeculativeError(Box::new(
                                ErrorMessage::EUnableToSpread(Box::new(EUnableToSpreadData {
                                    spread_loc: reason.loc().dupe(),
                                    object1: flow_js_utils::type_reference_with_reason_for_error(
                                        &object_type_of_slice(cx, slice2),
                                        r2.dupe(),
                                    ),
                                    object2: flow_js_utils::type_reference_with_reason_for_error(
                                        &object_type_of_slice(cx, inexact_slice),
                                        inexact_slice.reason.dupe(),
                                    ),
                                    propname: x.dupe(),
                                    error_kind:
                                        intermediate_error_types::ExactnessErrorKind::UnexpectedInexact,
                                    use_op: use_op.dupe(),
                                })),
                            ))));
                        }
                        if matches!(flags1.obj_kind, ObjKind::Indexed(_)) && !allow_inexact {
                            match spread_dict_prop_for_name(r1, x, dicts1) {
                                Some(p1) => Some(merge_props(&p1, p2)),
                                None => Some(p2.dupe()),
                            }
                        } else {
                            Some(p2.dupe())
                        }
                    } else {
                        Some(p2.dupe())
                    }
                }
            };
            if let Some(prop) = merged {
                result.insert(x.dupe(), prop);
            }
        }
        Ok(result.into())
    };
    let obj_kind = obj_type::obj_kind_from_dicts(
        dicts,
        if obj_type::is_exact(&flags1.obj_kind) && obj_type::is_exact(&flags2.obj_kind) {
            ObjKind::Exact
        } else {
            ObjKind::Inexact
        },
    );
    let exact_object_type = matches!(obj_kind, ObjKind::Inexact)
        && (exact1 || *exact_object_type1)
        && (exact2 || *exact_object_type2);
    let flags = Flags {
        obj_kind,
        react_dro: merge_dro(flags1.react_dro.clone(), flags2.react_dro.clone()),
    };
    let frozen = *frozen1 && *frozen2;
    let generics = flow_typing_generics::spread_append(generics1, generics2);
    // Track the most recent Flow-inexact contributor across intermediate indexed/exact
    // slices, because `obj_kind_from_dicts` turns `Inexact + dict` into `Indexed`.
    let inexact_slice = if matches!(flags2.obj_kind, ObjKind::Inexact) && !allow_inexact2 {
        Some(slice2.clone())
    } else {
        flow_inexact1.cloned()
    };
    match props {
        Ok(props) => Ok((
            false,
            inexact_slice,
            object::Slice {
                reason: reason.dupe(),
                strictness_kind: strictness_kind1.join(*strictness_kind2),
                props,
                flags,
                frozen,
                generics,
                interface: None,
                literal,
                exact_object_type,
            },
        )),
        Err(e) => Err(FlowJsException::Speculative(SpeculativeError(e))),
    }
}

pub fn spread<'cx>(
    subt_check: &dyn Fn(&mut Context<'cx>, UseOp, &Type, &Type) -> Result<(), FlowJsException>,
    cx: &mut Context<'cx>,
    use_op: &UseOp,
    reason: &Reason,
    allow_inexact: bool,
    strictness_kind: TypeStrictnessKind,
    literal: ObjLiteral,
    nel: (
        object::spread::AccElement,
        flow_data_structure_wrapper::list::FlowOcamlList<object::spread::AccElement>,
    ),
) -> Result<Vec1<(bool, Option<object::Slice>, object::Slice)>, FlowJsException> {
    let resolved_of_acc_element =
        |elem: object::spread::AccElement| -> Vec1<(bool, Option<object::Slice>, object::Slice)> {
            match elem {
                object::spread::AccElement::ResolvedSlice(resolved) => {
                    let items: Vec<_> = resolved.0.into_iter().map(|x| (false, None, x)).collect();
                    Vec1::try_from_vec(items).unwrap()
                }
                object::spread::AccElement::InlineSlice(inline) => {
                    let obj_kind =
                        obj_type::obj_kind_from_dicts(inline.dicts.to_vec(), ObjKind::Exact);
                    let flags = Flags {
                        obj_kind,
                        react_dro: None,
                    };
                    let props: properties::PropertiesMap = inline
                        .prop_map
                        .iter()
                        .map(|(name, prop)| {
                            (name.dupe(), read_prop(&inline.reason, &flags, name, prop))
                        })
                        .collect();
                    Vec1::new((
                        true,
                        None,
                        object::Slice {
                            reason: inline.reason.dupe(),
                            strictness_kind,
                            props,
                            flags,
                            frozen: false,
                            generics: inline.generics.clone(),
                            interface: None,
                            literal,
                            exact_object_type: false,
                        },
                    ))
                }
            }
        };
    let (x, xs) = nel;
    if xs.is_empty() {
        Ok(resolved_of_acc_element(x))
    } else {
        let x1 = xs.first().expect("non-empty").clone();
        let mut rest = xs.dupe();
        rest.drop_first();
        merge_result(
            |a, b| spread2(subt_check, cx, use_op, reason, allow_inexact, literal, a, b),
            resolved_of_acc_element,
            x,
            (x1, rest),
        )
    }
}

pub fn spread_mk_object<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    target: &object::spread::Target,
    slice: object::Slice,
) -> Type {
    let object::Slice {
        reason: _,
        strictness_kind,
        props,
        flags,
        frozen: _,
        generics,
        interface: _,
        literal: _,
        exact_object_type,
    } = slice;
    let mk_dro = |t: Type| -> Type {
        match &flags.react_dro {
            Some(react_dro) => Type::new(TypeInner::EvalT {
                type_: t,
                defer_use_t: TypeDestructorT::new(TypeDestructorTInner(
                    unknown_use(),
                    reason.dupe(),
                    Rc::new(Destructor::ReactDRO(Box::new(react_dro.clone()))),
                )),
                id: eval::Id::generate_id(),
            }),
            None => t,
        }
    };
    let (exact, exact_object_type, sealed) = match target {
        object::spread::Target::Annot { make_exact, .. } => {
            // Type spread result is exact if annotated to be exact
            (*make_exact, false, object::spread::SealType::Sealed)
        }
        object::spread::Target::Value { make_seal, .. } => {
            // Value spread result is exact if all inputs are exact, and an `ExactObjectType` if
            // the inputs that are not exact are `ExactObjectType`s
            (
                obj_type::is_exact(&flags.obj_kind),
                exact_object_type,
                *make_seal,
            )
        }
    };
    let as_const = sealed == object::spread::SealType::AsConst;
    let is_annot_target = matches!(target, object::spread::Target::Annot { .. });
    let obj_kind = match &flags.obj_kind {
        ObjKind::Indexed(_) => obj_type::map_dicts(
            |d| DictType {
                dict_polarity: Polarity::apply_const(as_const, d.dict_polarity),
                entry_loc: if is_annot_target {
                    None
                } else {
                    d.entry_loc.dupe()
                },
                ..d.dupe()
            },
            flags.obj_kind.clone(),
        ),
        _ if exact => ObjKind::Exact,
        _ => ObjKind::Inexact,
    };
    let frozen_seal = sealed == object::spread::SealType::Frozen;
    let flags = Flags {
        obj_kind,
        react_dro: None,
    };
    let positive_polarity = as_const || frozen_seal;
    let props_map: properties::PropertiesMap = props
        .iter()
        .map(|(k, p)| {
            let new_p = property::map_t_with_polarity(
                p,
                Polarity::object_literal_polarity(positive_polarity),
                |t| mk_dro(t.dupe()),
            );
            let new_p = if !positive_polarity && target.strictness_kind().is_typescript_loose() {
                match new_p.deref() {
                    PropertyInner::Method {
                        key_loc,
                        type_,
                        optional,
                        writable: false,
                    } => Property::new(PropertyInner::Method {
                        key_loc: key_loc.dupe(),
                        type_: type_.dupe(),
                        optional: *optional,
                        writable: true,
                    }),
                    _ => new_p,
                }
            } else {
                new_p
            };
            (k.dupe(), new_p)
        })
        .collect();
    let id = cx.generate_property_map(props_map);
    let proto = Type::new(TypeInner::ObjProtoT(reason.dupe()));
    let call = None;
    // The generics spread into an `ExactObjectType` wrap it, not its upper bound
    let obj_generics = if exact_object_type {
        flow_typing_generics::spread_empty()
    } else {
        generics.clone()
    };
    let t = mk_object_type(
        cx,
        reason,
        true,
        true,
        None,
        flow_common::subst_name::OpKind::Spread,
        &flags,
        call,
        id,
        proto,
        obj_generics,
        target.strictness_kind().join(strictness_kind),
        target.literal(),
    );
    if !exact_object_type {
        return t;
    }
    let t = obj_type::mk_exact_object_type_with_upper(reason.dupe(), t);
    wrap_generics(
        reason.dupe(),
        flow_common::subst_name::OpKind::Spread,
        generics,
        t,
    )
}

pub fn object_spread<'cx, A>(
    subt_check: &dyn Fn(&mut Context<'cx>, UseOp, &Type, &Type) -> Result<(), FlowJsException>,
    add_output: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        ErrorMessage<ALoc>,
    ) -> Result<(), FlowJsException>,
    return_: &dyn Fn(&mut Context<'cx>, UseOp, Type) -> Result<A, FlowJsException>,
    recurse: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        UseOp,
        &Reason,
        object::ResolveTool,
        object::Tool,
        Type,
    ) -> Result<A, FlowJsException>,
    options: &object::spread::Target,
    state: object::spread::State,
    cx: &mut Context<'cx>,
    use_op: UseOp,
    reason: &Reason,
    x: Vec1<object::Slice>,
) -> Result<A, FlowJsException> {
    object_spread_with_env::<A>(
        subt_check,
        add_output,
        return_,
        recurse,
        options,
        state,
        cx,
        &FlowJsEnv::entry(),
        use_op,
        reason,
        x,
    )
}

pub fn object_spread_with_env<'cx, A>(
    subt_check: &dyn Fn(&mut Context<'cx>, UseOp, &Type, &Type) -> Result<(), FlowJsException>,
    add_output: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        ErrorMessage<ALoc>,
    ) -> Result<(), FlowJsException>,
    return_: &dyn Fn(&mut Context<'cx>, UseOp, Type) -> Result<A, FlowJsException>,
    recurse: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        UseOp,
        &Reason,
        object::ResolveTool,
        object::Tool,
        Type,
    ) -> Result<A, FlowJsException>,
    options: &object::spread::Target,
    state: object::spread::State,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason: &Reason,
    x: Vec1<object::Slice>,
) -> Result<A, FlowJsException> {
    let reason = reason
        .dupe()
        .update_desc(|d| d.map(VirtualReasonDesc::invalidate_rtype_alias));
    let todo_rev = state.todo_rev;
    let acc = state.acc;
    let spread_id = state.spread_id;
    let union_t = state.union_t;
    let curr_resolve_idx = state.curr_resolve_idx;
    let curr_operand_loc = state.curr_operand_loc;
    let resolved = object::spread::AccElement::ResolvedSlice(object::Resolved(x.clone()));

    let mut acc: flow_data_structure_wrapper::list::FlowOcamlList<object::spread::AccElement> = acc;
    let mut resolved = resolved;
    let mut curr_resolve_idx = curr_resolve_idx;
    let mut todo_rev: flow_data_structure_wrapper::list::FlowOcamlList<object::spread::Operand> =
        todo_rev;
    // Before proceeding to the next spread step, we need to ensure that we aren't going to hit
    // exponential blowup due to multiple spread operands having multiple lower bounds. To do
    // that, we increment the amount of lower bounds found at this resolution index by
    // the amount of lower bounds found at this index. If multiple indices have multiple lower
    // bounds, Spread_cache.can_spread will return false and we can error instead of proceeding.
    //
    // Any other latent constraints involving this spread_id will also stop when they hit this
    // logic.
    let prev_can_spread = flow_typing_spread_cache::can_spread(cx.spread_cache(), spread_id);
    if !prev_can_spread {
        return return_(cx, use_op, any_t::error(reason.dupe()));
    }
    let cache = cx.spread_cache_mut();
    match (union_t, &x) {
        (None, x) => {
            for slice in x.iter() {
                flow_typing_spread_cache::add_lower_bound(
                    cache,
                    spread_id,
                    curr_resolve_idx,
                    curr_operand_loc.dupe(),
                    LowerBound::Slice(slice.clone()),
                    &Vec1::new(slice.clone()),
                );
            }
        }
        (Some(union_t), _) => {
            flow_typing_spread_cache::add_lower_bound(
                cache,
                spread_id,
                curr_resolve_idx,
                curr_operand_loc.dupe(),
                LowerBound::Union(union_t),
                &x,
            );
        }
    }
    let can_spread = flow_typing_spread_cache::can_spread(cx.spread_cache(), spread_id);
    if prev_can_spread && !can_spread {
        let ((loc1, group1), (loc2, group2)) =
            flow_typing_spread_cache::get_error_groups(cx.spread_cache(), spread_id);
        let operand_ref = |cx: &mut Context<'cx>, bound: LowerBound| match bound {
            LowerBound::Union(t) => flow_js_utils::type_reference_with_reason_for_error(
                &t,
                type_util::reason_of_t(&t).dupe(),
            ),
            LowerBound::Slice(slice) => flow_js_utils::type_reference_with_reason_for_error(
                &object_type_of_slice(cx, &slice),
                slice.reason.dupe(),
            ),
        };
        let operand_group =
            |cx: &mut Context<'cx>, group: LowerBoundGroup| ExponentialSpreadOperandGroup {
                first: operand_ref(cx, group.first),
                second: group.second.map(|bound| operand_ref(cx, bound)),
            };
        let operand1 = operand_group(cx, group1);
        let operand2 = operand_group(cx, group2);
        let loc = match (&operand1.second, &operand2.second) {
            (Some(_), None) => loc2.or(loc1),
            _ => loc1.or(loc2),
        }
        .unwrap_or_else(|| reason.loc().dupe());
        add_output(
            cx,
            env,
            ErrorMessage::EExponentialSpread(Box::new(EExponentialSpreadData {
                loc,
                spread_loc: reason.loc().dupe(),
                operand1,
                operand2,
                use_op: use_op.dupe(),
            })),
        )?;
        return return_(cx, use_op, any_t::error(reason.dupe()));
    }
    curr_resolve_idx += 1;
    loop {
        let operand = match todo_rev.first() {
            None => break,
            Some(o) => o.clone(),
        };
        todo_rev.drop_first();
        match operand {
            object::spread::Operand::Type(t, operand_loc) => {
                let resolve_tool = object::ResolveTool::Resolve(object::Resolve::Next);
                let mut new_acc = acc;
                new_acc.push_front(resolved);
                let state = object::spread::State {
                    todo_rev,
                    acc: new_acc,
                    spread_id,
                    union_t: None,
                    curr_resolve_idx,
                    curr_operand_loc: operand_loc,
                };
                let tool = object::Tool::Spread(Box::new((options.clone(), state)));
                return recurse(cx, env, use_op.dupe(), &reason, resolve_tool, tool, t);
            }
            object::spread::Operand::Slice(operand_slice) => {
                acc.push_front(resolved);
                resolved = object::spread::AccElement::InlineSlice(operand_slice);
                curr_resolve_idx += 1;
            }
        }
    }

    let t = match spread(
        subt_check,
        cx,
        &use_op,
        &reason,
        matches!(options, object::spread::Target::Annot { .. }),
        options.strictness_kind(),
        options.literal(),
        (resolved, acc),
    ) {
        Ok(result) => {
            let (first, rest) = result.split_off_first();
            match rest.len() {
                0 => spread_mk_object(cx, &reason, options, first.2),
                _ => {
                    let mut rest_iter = rest.into_iter();
                    let second = rest_iter.next().unwrap();
                    let t0 = spread_mk_object(cx, &reason, options, first.2);
                    let t1 = spread_mk_object(cx, &reason, options, second.2);
                    let ts: Rc<[Type]> = rest_iter
                        .map(|(_, _, s)| spread_mk_object(cx, &reason, options, s))
                        .collect();
                    Type::new(TypeInner::UnionT(
                        reason.dupe(),
                        union_rep::make(None, union_rep::UnionKind::UnknownKind, t0, t1, ts),
                    ))
                }
            }
        }
        Err(FlowJsException::Speculative(e)) => {
            add_output(cx, env, *e.0)?;
            any_t::error(reason.dupe())
        }
        Err(other) => return Err(other),
    };
    return_(cx, use_op, t)
}

fn check_config2<'cx>(
    cx: &mut Context<'cx>,
    pmap: &properties::PropertiesMap,
    slice: &object::Slice,
) -> (Type, Vec<(ALoc, Name, ALoc)>) {
    let reason = &slice.reason;
    let props = &slice.props;
    let flags = &slice.flags;
    let generics = slice.generics.clone();
    let dicts = obj_type::get_dicts(&flags.obj_kind);
    let mut duplicate_props_in_spread: Vec<(ALoc, Name, ALoc)> = vec![];
    // Project any Property into a slice-shape Property (flattening Get/Set/GetSet via
    // read_prop) and then force Positive polarity for Field.
    let property_to_config_property = |x: &Name, p: &Property| -> Property {
        property::with_polarity(&read_prop(reason, flags, x, p), Polarity::Positive)
    };
    let mut merged_props: properties::PropertiesMap = pmap
        .iter()
        .map(|(x, p1)| (x.dupe(), property_to_config_property(x, p1)))
        .collect();
    for (x, p2) in props.iter() {
        match pmap.get(x) {
            Some(p1) => {
                let first = property::first_loc(p1).unwrap_or_else(|| reason.loc().dupe());
                let second = property::first_loc(p2)
                    .unwrap_or_else(|| type_util::reason_of_t(property::type_(p2)).loc().dupe());
                duplicate_props_in_spread.push((first, x.dupe(), second));
            }
            None => {
                merged_props.insert(x.dupe(), property_to_config_property(x, p2));
            }
        }
    }
    let obj_kind = obj_type::obj_kind_from_dicts(
        dicts.to_vec(),
        if obj_type::is_exact(&flags.obj_kind) {
            ObjKind::Exact
        } else {
            ObjKind::Inexact
        },
    );
    let flags = Flags {
        obj_kind,
        react_dro: flags.react_dro.clone(),
    };
    let id = cx.generate_property_map(merged_props);
    let proto = Type::new(TypeInner::ObjProtoT(reason.dupe()));
    let call = None;
    let t = mk_object_type(
        cx,
        reason,
        false,
        true,
        None,
        flow_common::subst_name::OpKind::CheckConfig,
        &flags,
        call,
        id,
        proto,
        generics,
        slice.strictness_kind,
        slice.literal,
    );
    (t, duplicate_props_in_spread)
}

pub fn check_component_config<'cx, A>(
    add_output: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        ErrorMessage<ALoc>,
    ) -> Result<(), FlowJsException>,
    return_: &dyn Fn(&mut Context<'cx>, UseOp, Type) -> Result<A, FlowJsException>,
    pmap: &properties::PropertiesMap,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason: &Reason,
    x: Vec1<object::Slice>,
) -> Result<A, FlowJsException> {
    let xs: Vec<Type> = x
        .iter()
        .map(|xelt| {
            let (o, duplicate_props_in_spread) = check_config2(cx, pmap, xelt);
            if !duplicate_props_in_spread.is_empty() {
                let duplicates = Vec1::try_from_vec(duplicate_props_in_spread).unwrap();
                add_output(
                    cx,
                    env,
                    ErrorMessage::EDuplicateComponentProp(Box::new(EDuplicateComponentPropData {
                        spread: reason.loc().dupe(),
                        duplicates,
                    })),
                )?;
            }
            Ok(o)
        })
        .collect::<Result<_, FlowJsException>>()?;
    let t = match xs.as_slice() {
        [x] => x.dupe(),
        [x0, x1, rest @ ..] => Type::new(TypeInner::UnionT(
            reason.dupe(),
            union_rep::make(
                None,
                union_rep::UnionKind::UnknownKind,
                x0.dupe(),
                x1.dupe(),
                rest.iter().duped().collect::<Rc<[_]>>(),
            ),
        )),
        [] => unreachable!(),
    };
    return_(cx, use_op, t)
}

// Object Rest

pub fn object_rest<'cx, A>(
    return_: &dyn Fn(&mut Context<'cx>, Type) -> Result<A, FlowJsException>,
    recurse: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        UseOp,
        &Reason,
        object::ResolveTool,
        object::Tool,
        Type,
    ) -> Result<A, FlowJsException>,
    subt_check: &dyn Fn(UseOp, &mut Context<'cx>, (&Type, &Type)) -> Result<(), FlowJsException>,
    options: &object::rest::MergeMode,
    state: &object::rest::State,
    cx: &mut Context<'cx>,
    use_op: UseOp,
    reason: &Reason,
    x: Vec1<object::Slice>,
) -> Result<A, FlowJsException> {
    object_rest_with_env::<A>(
        return_,
        recurse,
        subt_check,
        options,
        state,
        cx,
        &FlowJsEnv::entry(),
        use_op,
        reason,
        x,
    )
}

pub fn object_rest_with_env<'cx, A>(
    return_: &dyn Fn(&mut Context<'cx>, Type) -> Result<A, FlowJsException>,
    recurse: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        UseOp,
        &Reason,
        object::ResolveTool,
        object::Tool,
        Type,
    ) -> Result<A, FlowJsException>,
    subt_check: &dyn Fn(UseOp, &mut Context<'cx>, (&Type, &Type)) -> Result<(), FlowJsException>,
    options: &object::rest::MergeMode,
    state: &object::rest::State,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason: &Reason,
    x: Vec1<object::Slice>,
) -> Result<A, FlowJsException> {
    // Subtract the second slice from the first slice and return the difference
    // slice. The runtime implementation of this type operation is:
    //
    // ```js
    //      const result = {};
    //
    //      for (const p in props1) {
    //        if (hasOwnProperty(props1, p)) {
    //          if (!hasOwnProperty(props2, p)) {
    //            result[p] = props1[p];
    //          }
    //        }
    //      }
    // ```
    //
    // The resulting object only has a property if the property is own in props1 and
    // it is not an own property of props2.
    let rest = |cx: &mut Context<'cx>,
                use_op: &UseOp,
                merge_mode: &object::rest::MergeMode,
                object::Slice {
                    reason: r1,
                    strictness_kind,
                    props: props1,
                    flags: flags1,
                    frozen: _,
                    generics: generics1,
                    interface,
                    literal: literal1,
                    exact_object_type: _,
                }: &object::Slice,
                object::Slice {
                    reason: r2,
                    strictness_kind: _,
                    props: props2,
                    flags: flags2,
                    frozen: _,
                    generics: generics2,
                    interface: _,
                    literal: _,
                    exact_object_type: _,
                }: &object::Slice|
     -> Result<Type, FlowJsException> {
        let dicts1 = obj_type::get_dicts(&flags1.obj_kind);
        let dicts2 = obj_type::get_dicts(&flags2.obj_kind);
        let mut props = properties::PropertiesMap::new();
        for (k, p1, p2) in props1.iter_union(props2) {
            let gp1 = get_prop(r1, k, p1, dicts1);
            let gp2 = get_prop(r2, k, p2, dicts2);
            let gp1 = gp1.as_deref();
            let gp2 = gp2.as_deref();
            let exact2 = obj_type::is_exact(&flags2.obj_kind);
            let result: Option<Property> = match (merge_mode, gp1, gp2, exact2) {
                // If neither object has the prop then we don't add a prop to our result here.
                (
                    object::rest::MergeMode::SpreadReversal | object::rest::MergeMode::Omit,
                    None,
                    None,
                    _,
                ) => None,
                (object::rest::MergeMode::SpreadReversal, Some(p1), None, _) => {
                    Some(property::with_polarity(p1, Polarity::Positive))
                }
                (object::rest::MergeMode::Omit, Some(p1), None, _) => Some(p1.dupe()),
                (
                    object::rest::MergeMode::SpreadReversal | object::rest::MergeMode::Omit,
                    Some(_),
                    Some(_),
                    _,
                ) => None,
                (
                    object::rest::MergeMode::SpreadReversal | object::rest::MergeMode::Omit,
                    None,
                    _,
                    _,
                ) => None,
            };
            if let Some(prop) = result {
                props.insert(k.dupe(), prop);
            }
        }
        let dicts: Vec<DictType> = match (dicts1, dicts2) {
            ([], _) => vec![],
            (ds1, []) => ds1
                .iter()
                .map(|d| DictType {
                    entry_loc: None,
                    ..d.dupe()
                })
                .collect(),
            (ds1, ds2) => {
                let mut out = Vec::with_capacity(ds1.len());
                for (d1_idx, d1) in ds1.iter().enumerate() {
                    let mut overlapped = false;
                    for (d2_idx, d2) in ds2.iter().enumerate() {
                        if slice_keys_overlap(&d1.key, &d2.key) {
                            overlapped = true;
                            if dicts_interact(ds1, d1_idx, ds2, d2_idx) {
                                subt_check(use_op.dupe(), cx, (&d1.value, &d2.value))?;
                            }
                        }
                    }
                    if overlapped {
                        out.push(DictType {
                            dict_name: None,
                            key: d1.key.dupe(),
                            value: type_util::slot_value_t(&d1.value, true),
                            dict_polarity: Polarity::Neutral,
                            entry_loc: None,
                        });
                    } else {
                        out.push(DictType {
                            entry_loc: None,
                            ..d1.dupe()
                        });
                    }
                }
                out
            }
        };
        let obj_kind = match (&flags1.obj_kind, merge_mode) {
            (ObjKind::Exact, _) => ObjKind::Exact,
            (ObjKind::Indexed(_), _) => obj_type::obj_kind_from_dicts(dicts, ObjKind::Inexact),
            (ObjKind::Inexact, object::rest::MergeMode::Omit) => ObjKind::Exact,
            _ => ObjKind::Inexact,
        };
        let flags = Flags {
            obj_kind,
            react_dro: flags1.react_dro.clone(),
        };
        let generics = flow_typing_generics::spread_subtract(generics1, generics2);
        let id = cx.generate_property_map(props);
        let proto = Type::new(TypeInner::ObjProtoT(r1.dupe()));
        let call = None;
        let (rest_reason, rest_interface, rest_literal) = match merge_mode {
            object::rest::MergeMode::Omit => {
                (reason.dupe(), interface.clone(), ObjLiteral::NonLiteral)
            }
            _ => (r1.dupe(), None, *literal1),
        };
        Ok(mk_object_type(
            cx,
            &rest_reason,
            false,
            true,
            rest_interface.clone(),
            flow_common::subst_name::OpKind::Spread,
            &flags,
            call,
            id,
            proto,
            generics.clone(),
            *strictness_kind,
            rest_literal,
        ))
    };
    match state {
        object::rest::State::One(t) => {
            let resolve_tool = object::ResolveTool::Resolve(object::Resolve::Next);
            let state = object::rest::State::Done(object::Resolved(x));
            let tool = object::Tool::Rest(Box::new((*options, state)));
            recurse(cx, env, use_op, reason, resolve_tool, tool, t.dupe())
        }
        object::rest::State::Done(base) => {
            let mut xs: Vec<Type> = Vec::new();
            for slice in base.0.iter() {
                for x_slice in x.iter() {
                    xs.push(rest(cx, &use_op, options, slice, x_slice)?);
                }
            }
            let t = match xs.as_slice() {
                [x] => x.dupe(),
                [x0, x1, rest @ ..] => Type::new(TypeInner::UnionT(
                    reason.dupe(),
                    union_rep::make(
                        None,
                        union_rep::UnionKind::UnknownKind,
                        x0.dupe(),
                        x1.dupe(),
                        rest.iter().duped().collect::<Rc<[_]>>(),
                    ),
                )),
                [] => unreachable!(),
            };
            return_(cx, t)
        }
    }
}

fn root_use_op_unwrapping_speculation(mut use_op: &UseOp) -> &VirtualRootUseOp<ALoc> {
    loop {
        match root_of_use_op(use_op) {
            VirtualRootUseOp::Speculation(inner) => use_op = inner,
            root => return root,
        }
    }
}

fn exact_op_loc(use_op: &UseOp, reason: &Reason) -> ALoc {
    match root_use_op_unwrapping_speculation(use_op) {
        VirtualRootUseOp::TypeApplication {
            type_:
                TypeApplicationTarget::Reason(op_reason)
                | TypeApplicationTarget::Typeof(
                    deref!(TypeofApplicationData {
                        reason: op_reason,
                        ..
                    }),
                ),
        } => op_reason.loc().dupe(),
        VirtualRootUseOp::FunCall(deref!(FunCallData { op, .. }))
        | VirtualRootUseOp::FunCallMethod(deref!(FunCallMethodData { op, .. })) => op.loc().dupe(),
        _ => reason.loc().dupe(),
    }
}

// Object Make Exact
pub fn object_make_exact<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: &UseOp,
    reason: &Reason,
    x: Vec1<object::Slice>,
) -> Result<Type, FlowJsException> {
    let mk_exact_object = |object::Slice {
                               reason: r,
                               strictness_kind,
                               props,
                               flags,
                               frozen: _,
                               generics,
                               interface,
                               literal,
                               exact_object_type: _,
                           }: &object::Slice|
     -> Result<Type, FlowJsException> {
        match interface {
            Some((interface_t, _)) => {
                flow_js_utils::add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EUnsupportedExact(Box::new(EUnsupportedExactData {
                        loc: exact_op_loc(use_op, reason),
                        value_loc: r.loc().dupe(),
                        value_desc: TypeOrTypeDescT::Type(interface_t.dupe()),
                    })),
                )?;
                Ok(any_t::error(reason.dupe()))
            }
            None => {
                let props_map = props.dupe();
                // This case analysis aims at recovering a potential type alias associated
                // with an $Exact<> constructor.
                let reason_obj = match reason.desc(false) {
                    Some(VirtualReasonDesc::RTypeAlias(deref!((n, loc, _)))) => {
                        let n = n.dupe();
                        let loc = loc.dupe();
                        r.dupe().update_desc(|d| match &d {
                            Some(VirtualReasonDesc::RTypeAlias(deref!((_, _, desc)))) => {
                                Some(VirtualReasonDesc::RTypeAlias(Arc::new((
                                    n.dupe(),
                                    loc.dupe(),
                                    desc.dupe(),
                                ))))
                            }
                            _ => Some(VirtualReasonDesc::RTypeAlias(Arc::new((
                                n.dupe(),
                                loc.dupe(),
                                d.map(Arc::new),
                            )))),
                        })
                    }
                    _ => {
                        // If [r] is an RTypeAlias, then this alias is no longer valid.
                        r.dupe()
                            .update_desc(|d| d.map(VirtualReasonDesc::invalidate_rtype_alias))
                    }
                };
                let flags = Flags {
                    obj_kind: match &flags.obj_kind {
                        ObjKind::Inexact => ObjKind::Exact,
                        k => obj_type::map_dicts(
                            |d| DictType {
                                entry_loc: None,
                                ..d.dupe()
                            },
                            k.clone(),
                        ),
                    },
                    react_dro: flags.react_dro.clone(),
                };
                let call = None;
                let id = cx.generate_property_map(props_map);
                let proto = Type::new(TypeInner::ObjProtoT(reason.dupe()));
                Ok(mk_object_type(
                    cx,
                    &reason_obj,
                    false,
                    true,
                    None,
                    flow_common::subst_name::OpKind::MakeExact,
                    &flags,
                    call,
                    id,
                    proto,
                    generics.clone(),
                    *strictness_kind,
                    *literal,
                ))
            }
        }
    };
    let mapped: Vec<Type> = x.iter().map(mk_exact_object).collect::<Result<_, _>>()?;
    Ok(match mapped.as_slice() {
        [t] => t.dupe(),
        [t0, t1, rest @ ..] => Type::new(TypeInner::UnionT(
            reason.dupe(),
            union_rep::make(
                None,
                union_rep::UnionKind::UnknownKind,
                t0.dupe(),
                t1.dupe(),
                rest.iter().duped().collect::<Rc<[_]>>(),
            ),
        )),
        _ => unreachable!("Vec1 guarantees non-empty"),
    })
}

// Object Read Only
pub fn object_read_only<'cx>(
    cx: &mut Context<'cx>,
    reason: &Reason,
    x: Vec1<object::Slice>,
) -> Type {
    let polarity = Polarity::Positive;
    let mk_read_only_object = |object::Slice {
                                   reason: r,
                                   strictness_kind,
                                   props,
                                   flags,
                                   frozen: _,
                                   generics,
                                   interface,
                                   literal,
                                   exact_object_type: _,
                               }: &object::Slice|
     -> Type {
        let props_map = props.ident_map(|p| property::with_polarity(p, polarity));
        let flags = Flags {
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
        let id = cx.generate_property_map(props_map);
        let proto = Type::new(TypeInner::ObjProtoT(r.dupe()));
        mk_object_type(
            cx,
            r,
            false,
            true,
            interface.clone(),
            flow_common::subst_name::OpKind::ReadOnly,
            &flags,
            call,
            id,
            proto,
            generics.clone(),
            *strictness_kind,
            *literal,
        )
    };
    let mapped: Vec<Type> = x.iter().map(mk_read_only_object).collect();
    match mapped.as_slice() {
        [t] => t.dupe(),
        [t0, t1, rest @ ..] => Type::new(TypeInner::UnionT(
            reason.dupe(),
            union_rep::make(
                None,
                union_rep::UnionKind::UnknownKind,
                t0.dupe(),
                t1.dupe(),
                rest.iter().duped().collect::<Rc<[_]>>(),
            ),
        )),
        _ => unreachable!("Vec1 guarantees non-empty"),
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ObjectUpdateOptionalityKind {
    Partial,
    Required,
}

pub fn object_update_optionality<'cx>(
    kind: ObjectUpdateOptionalityKind,
    cx: &mut Context<'cx>,
    reason: &Reason,
    x: Vec1<object::Slice>,
) -> Type {
    let mk_object = |object::Slice {
                         reason: r,
                         strictness_kind,
                         props,
                         flags,
                         frozen,
                         generics,
                         interface,
                         literal,
                         exact_object_type: _,
                     }: &object::Slice|
     -> Type {
        let polarity_for = |orig: Polarity| {
            if *frozen { Polarity::Positive } else { orig }
        };
        let props_map: properties::PropertiesMap = props
            .iter()
            .map(|(k, p)| {
                // Methods pass through optionality unchanged. Fields become optional or
                // required per `kind`, plus the frozen-overridden polarity.
                let polarity = polarity_for(property::polarity(p));
                let new_p = match p.deref() {
                    PropertyInner::Field(fd) => {
                        let optional = match kind {
                            ObjectUpdateOptionalityKind::Partial => true,
                            ObjectUpdateOptionalityKind::Required => false,
                        };
                        if fd.polarity == polarity && fd.optional == optional {
                            p.dupe()
                        } else {
                            Property::new(PropertyInner::Field(FieldData {
                                polarity,
                                optional,
                                ..fd.dupe()
                            }))
                        }
                    }
                    PropertyInner::Method { .. } if *frozen => {
                        property::with_polarity(p, Polarity::Positive)
                    }
                    _ => p.dupe(),
                };
                (k.dupe(), new_p)
            })
            .collect();
        let flags = Flags {
            obj_kind: obj_type::map_dicts(
                |d| DictType {
                    entry_loc: None,
                    ..d.dupe()
                },
                flags.obj_kind.clone(),
            ),
            react_dro: flags.react_dro.clone(),
        };
        let call = None;
        let id = cx.generate_property_map(props_map);
        let proto = Type::new(TypeInner::ObjProtoT(reason.dupe()));
        let op_kind = match kind {
            ObjectUpdateOptionalityKind::Partial => flow_common::subst_name::OpKind::Partial,
            ObjectUpdateOptionalityKind::Required => flow_common::subst_name::OpKind::Required,
        };
        mk_object_type(
            cx,
            r,
            false,
            true,
            interface.clone(),
            op_kind,
            &flags,
            call,
            id,
            proto,
            generics.clone(),
            *strictness_kind,
            *literal,
        )
    };
    let mapped: Vec<Type> = x.iter().map(mk_object).collect();
    match mapped.as_slice() {
        [t] => t.dupe(),
        [t0, t1, rest @ ..] => Type::new(TypeInner::UnionT(
            reason.dupe(),
            union_rep::make(
                None,
                union_rep::UnionKind::UnknownKind,
                t0.dupe(),
                t1.dupe(),
                rest.iter().duped().collect::<Rc<[_]>>(),
            ),
        )),
        _ => unreachable!("Vec1 guarantees non-empty"),
    }
}

/// How [`intersect_slices`] combines what two slices share.
pub(crate) trait SliceIntersection {
    /// The flow environment used to compare indexer keys for equality.
    fn env(&self) -> &FlowJsEnv;
    /// The type of a prop or indexer present in both slices.
    fn intersect(&self, cx: &mut Context<'_>, left: Type, right: Type) -> Type;
    /// The polarity of an indexer, merged or read for a named prop.
    fn dict_polarity(&self, polarity: Polarity) -> Polarity;
    /// The type of a prop that one slice declares optional and the other requires.
    fn optional_prop_type(&self, t: Type) -> Type;
    /// Whether a slice's indexer also types the props that only the other slice declares.
    fn indexer_types_other_props(&self) -> bool;
}

/// Shared props stay plain intersections, and an indexer in both slices keeps the variance both
/// allow: spreads and rests, which copy props into a new object, have already made the indexers of
/// their slices neutral (see `object_tool_dict_polarity_override`). A prop required by one slice is
/// present in the result, so it takes the other slice's declared type.
struct ObjectKitIntersection<'a> {
    env: &'a FlowJsEnv,
    reason: &'a Reason,
}

impl SliceIntersection for ObjectKitIntersection<'_> {
    fn env(&self) -> &FlowJsEnv {
        self.env
    }

    fn intersect(&self, cx: &mut Context<'_>, left: Type, right: Type) -> Type {
        if flow_typing_flow_common::concrete_type_eq::eq_with_env(cx, self.env, &left, &right) {
            left
        } else {
            Type::new(TypeInner::IntersectionT(
                self.reason.dupe(),
                inter_rep::make(left, right, Rc::from([])),
            ))
        }
    }

    fn dict_polarity(&self, polarity: Polarity) -> Polarity {
        polarity
    }

    fn optional_prop_type(&self, t: Type) -> Type {
        t
    }

    fn indexer_types_other_props(&self) -> bool {
        true
    }
}

/// A class or interface merged with its super, like an intersection, except that
/// an indexer does not type the props declared on the other side: a property
/// lookup finds a member declared anywhere on the chain before it falls back to
/// an indexer (see `LookupTData::indexer_fallback`).
struct ObjectKitInheritance<'a>(ObjectKitIntersection<'a>);

impl SliceIntersection for ObjectKitInheritance<'_> {
    fn env(&self) -> &FlowJsEnv {
        self.0.env()
    }

    fn intersect(&self, cx: &mut Context<'_>, left: Type, right: Type) -> Type {
        self.0.intersect(cx, left, right)
    }

    fn dict_polarity(&self, polarity: Polarity) -> Polarity {
        self.0.dict_polarity(polarity)
    }

    fn optional_prop_type(&self, t: Type) -> Type {
        self.0.optional_prop_type(t)
    }

    fn indexer_types_other_props(&self) -> bool {
        false
    }
}

/// The variance of a prop or indexer that both members of an intersection declare: what either
/// allows, so a read-only one and a write-only one make one that is both.
fn intersect_polarity(p1: Polarity, p2: Polarity) -> Polarity {
    if Polarity::equal(p1, p2) {
        p1
    } else {
        Polarity::Neutral
    }
}

// Intersect two object slices into one slice.
//
// In general it is unsound to combine intersection types, but since object
// kit utilities never write to their arguments, it is safe in this specific
// case.
//
// {...{p:T}&{q:U}} = {...{p:T,q:U}}
// {...{p:T}&{p:U}} = {...{p:T&U}}
// {...A&(B|C)} = {...(A&B)|(A&C)}
// {...(A|B)&C} = {...(A&C)|(B&C)}
fn intersect_slice_contents<'cx>(
    cx: &mut Context<'cx>,
    policy: &impl SliceIntersection,
    object::Slice {
        reason: r1,
        strictness_kind: _,
        props: props1,
        flags: flags1,
        frozen: frozen1,
        generics: generics1,
        interface: _,
        literal: _,
        exact_object_type: _,
    }: &object::Slice,
    object::Slice {
        reason: r2,
        strictness_kind: _,
        props: props2,
        flags: flags2,
        frozen: frozen2,
        generics: generics2,
        interface: _,
        literal: _,
        exact_object_type: _,
    }: &object::Slice,
) -> (
    properties::PropertiesMap,
    Flags,
    bool,
    object::GenericSpreadId,
) {
    let dicts1 = obj_type::get_dicts(&flags1.obj_kind);
    let dicts2 = obj_type::get_dicts(&flags2.obj_kind);
    let (other_dicts1, other_dicts2): (&[DictType], &[DictType]) =
        if policy.indexer_types_other_props() {
            (dicts1, dicts2)
        } else {
            (&[], &[])
        };
    let mut merge_props = |q1: &Property, q2: &Property| -> Property {
        let m1 = property::is_method(q1);
        let m2 = property::is_method(q2);
        let p1 = property::polarity(q1);
        let p2 = property::polarity(q2);
        let key_loc = property::first_loc(q1);
        let (t1, opt1) = type_optionality(q1);
        let (t2, opt2) = type_optionality(q2);
        let t1 = if opt1 && !opt2 {
            policy.optional_prop_type(t1)
        } else {
            t1
        };
        let t2 = if opt2 && !opt1 {
            policy.optional_prop_type(t2)
        } else {
            t2
        };
        let t = policy.intersect(cx, t1, t2);
        let polarity = if (m1 || m2) && (property::is_writable(q1) || property::is_writable(q2)) {
            Polarity::Neutral
        } else {
            intersect_polarity(p1, p2)
        };
        mk_slice_prop(key_loc, t, polarity, m1 || m2, opt1 && opt2)
    };
    // A key read from an indexer is present exactly when the prop it merges with is.
    let read_dict_prop = |r: &Reason, d: &DictType, optional: bool| -> Property {
        mk_slice_prop(
            Some(type_util::loc_of_t(&d.key).dupe()),
            read_dict(r, d),
            policy.dict_polarity(d.dict_polarity),
            false,
            optional,
        )
    };
    let mut props = properties::PropertiesMap::new();
    for (k, p1, p2) in props1.iter_union(props2) {
        let result = match (p1, p2) {
            (None, None) => None,
            (Some(p1), Some(p2)) => Some(merge_props(p1, p2)),
            (Some(p1), None) => {
                let opt = property::is_optional(p1);
                let mut acc = p1.dupe();
                for d2 in matching_dicts_for_name(r2, k, other_dicts2) {
                    acc = merge_props(&acc, &read_dict_prop(r2, d2, opt));
                }
                Some(acc)
            }
            (None, Some(p2)) => {
                let opt = property::is_optional(p2);
                let mut acc = p2.dupe();
                for d1 in matching_dicts_for_name(r1, k, other_dicts1) {
                    acc = merge_props(&read_dict_prop(r1, d1, opt), &acc);
                }
                Some(acc)
            }
        };
        if let Some(prop) = result {
            props.insert(k.dupe(), prop);
        }
    }
    let dicts: Vec<DictType> = match (dicts1, dicts2) {
        ([], []) => vec![],
        (ds, []) | ([], ds) => ds
            .iter()
            .map(|d| DictType {
                entry_loc: None,
                ..d.dupe()
            })
            .collect(),
        (ds1, ds2) => {
            // When `policy.indexer_types_other_props()` is true (object intersection /
            // normalization), only key domains covered by both sides survive; when false
            // (interface/class inheritance), indexers from either side are additive.
            let restrict_to_overlap = policy.indexer_types_other_props();
            let intersect_dicts = |cx: &mut Context<'cx>,
                                   key: Type,
                                   left: &[&DictType],
                                   right: &[&DictType]|
             -> Option<DictType> {
                let mut iter = left
                    .iter()
                    .map(|d| (read_dict(r1, d), d.dict_polarity))
                    .chain(right.iter().map(|d| (read_dict(r2, d), d.dict_polarity)));
                let (mut value, mut pol) = iter.next()?;
                for (v, p) in iter {
                    value = policy.intersect(cx, value, v);
                    pol = intersect_polarity(pol, p);
                }
                Some(DictType {
                    dict_name: None,
                    key,
                    value,
                    dict_polarity: policy.dict_polarity(pol),
                    entry_loc: None,
                })
            };
            let mut merged = Vec::with_capacity(ds1.len() + ds2.len());
            let mut emitted1 = vec![false; ds1.len()];
            let mut emitted2 = vec![false; ds2.len()];
            for (i, d1) in ds1.iter().enumerate() {
                let cov2 = most_specific_covering(cx, policy.env(), &d1.key, ds2);
                if !cov2.is_empty() || !restrict_to_overlap {
                    if let Some(d) = intersect_dicts(cx, d1.key.dupe(), &[d1], &cov2) {
                        emitted1[i] = true;
                        for (j, d2) in ds2.iter().enumerate() {
                            if slice_keys_equiv(cx, policy.env(), &d1.key, &d2.key) {
                                emitted2[j] = true;
                            }
                        }
                        merged.push(d);
                    }
                }
            }
            for (j, d2) in ds2.iter().enumerate() {
                if emitted2[j] {
                    continue;
                }
                let cov1 = most_specific_covering(cx, policy.env(), &d2.key, ds1);
                if !cov1.is_empty() || !restrict_to_overlap {
                    if let Some(d) = intersect_dicts(cx, d2.key.dupe(), &cov1, &[d2]) {
                        emitted2[j] = true;
                        merged.push(d);
                    }
                }
            }
            // Incomparable overlapping pairs for object intersection (e.g.
            // `[boolean | symbol] & [symbol | bigint]`), skipping pairs where both sides
            // were already emitted (preserving `A & A` idempotence).
            if restrict_to_overlap {
                for (i, d1) in ds1.iter().enumerate() {
                    for (j, d2) in ds2.iter().enumerate() {
                        if (emitted1[i] && emitted2[j])
                            || slice_keys_equiv(cx, policy.env(), &d1.key, &d2.key)
                            || slice_key_sub(&d1.key, &d2.key)
                            || slice_key_sub(&d2.key, &d1.key)
                            || !slice_keys_overlap(&d1.key, &d2.key)
                        {
                            continue;
                        }
                        let key = policy.intersect(cx, d1.key.dupe(), d2.key.dupe());
                        if matches!(
                            key.deref(),
                            TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::EmptyT)
                        ) {
                            continue;
                        }
                        let cov1 = most_specific_covering(cx, policy.env(), &key, ds1);
                        let cov2 = most_specific_covering(cx, policy.env(), &key, ds2);
                        if let Some(d) = intersect_dicts(cx, key, &cov1, &cov2) {
                            merged.push(d);
                        }
                    }
                }
            }
            if restrict_to_overlap && merged.is_empty() {
                let k1 = flow_js_utils::union_of_dict_keys(r1.dupe(), ds1);
                let k2 = flow_js_utils::union_of_dict_keys(r2.dupe(), ds2);
                let v1 = type_util::union_of_ts(
                    r1.dupe(),
                    ds1.iter().map(|d| read_dict(r1, d)).collect(),
                    None,
                );
                let v2 = type_util::union_of_ts(
                    r2.dupe(),
                    ds2.iter().map(|d| read_dict(r2, d)).collect(),
                    None,
                );
                let p1 = ds1
                    .iter()
                    .map(|d| d.dict_polarity)
                    .reduce(intersect_polarity)
                    .unwrap_or(Polarity::Neutral);
                let p2 = ds2
                    .iter()
                    .map(|d| d.dict_polarity)
                    .reduce(intersect_polarity)
                    .unwrap_or(Polarity::Neutral);
                merged.push(DictType {
                    dict_name: None,
                    key: policy.intersect(cx, k1, k2),
                    value: policy.intersect(cx, v1, v2),
                    dict_polarity: policy.dict_polarity(intersect_polarity(p1, p2)),
                    entry_loc: None,
                });
            }
            merged
        }
    };
    let obj_kind = obj_type::obj_kind_from_dicts(
        dicts,
        // TODO(jmbrown): Audit this condition. Should this be a conjunction?
        if obj_type::is_exact(&flags1.obj_kind) || obj_type::is_exact(&flags2.obj_kind) {
            ObjKind::Exact
        } else {
            ObjKind::Inexact
        },
    );
    let flags = Flags {
        obj_kind,
        react_dro: flags1.react_dro.clone().or(flags2.react_dro.clone()),
    };
    let frozen = *frozen1 || *frozen2;
    let generics = flow_typing_generics::spread_append(generics1, generics2);
    (props, flags, frozen, generics)
}

pub fn intersect2_with_reason<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    intersection_loc: ALoc,
    x1: &object::Slice,
    x2: &object::Slice,
) -> object::Slice {
    let slice_reason = flow_common::reason::mk_reason(None, intersection_loc);
    intersect_slices(
        cx,
        &ObjectKitIntersection { env, reason },
        &slice_reason,
        x1,
        x2,
    )
}

pub(crate) fn intersect_slices<'cx>(
    cx: &mut Context<'cx>,
    policy: &impl SliceIntersection,
    reason: &Reason,
    x1: &object::Slice,
    x2: &object::Slice,
) -> object::Slice {
    let (props, flags, frozen, generics) = intersect_slice_contents(cx, policy, x1, x2);
    object::Slice {
        reason: reason.dupe(),
        strictness_kind: x1.strictness_kind.join(x2.strictness_kind),
        props,
        flags,
        frozen,
        generics,
        interface: None,
        literal: ObjLiteral::NonLiteral,
        exact_object_type: false,
    }
}

pub fn resolved<'cx, A>(
    next: &dyn Fn(&mut Context<'cx>, UseOp, &object::Tool, &Reason, Vec1<object::Slice>) -> A,
    recurse: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        UseOp,
        &Reason,
        object::ResolveTool,
        &object::Tool,
        Type,
    ) -> A,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason: &Reason,
    resolve_tool: object::Resolve,
    tool: &object::Tool,
    x: Vec1<object::Slice>,
) -> A {
    match resolve_tool {
        object::Resolve::Next => next(cx, use_op, tool, reason, x),
        object::Resolve::List0(types, join) => {
            let (t, todo) = types.split_off_first();
            let resolve_tool = object::ResolveTool::Resolve(object::Resolve::List(
                todo.into(),
                Vec1::new(object::Resolved(x)),
                join,
            ));
            recurse(cx, env, use_op, reason, resolve_tool, tool, t)
        }
        object::Resolve::List(todo, done_rev, join) => {
            match &*todo {
                [] => {
                    let x = match join.1 {
                        object::JoinOp::Or => {
                            let mut all_resolved = vec![x];
                            for resolved in done_rev.iter() {
                                all_resolved.push(resolved.0.clone());
                            }
                            // Concatenate all Vec1<Slice> into one Vec1<Slice>
                            let mut items: Vec<object::Slice> = Vec::new();
                            for r in all_resolved {
                                items.extend(r);
                            }
                            Vec1::try_from_vec(items).unwrap()
                        }
                        object::JoinOp::And => {
                            let loc = join.0.dupe();
                            let (first_done, rest_done) = done_rev.split_off_first();
                            merge(
                                |s1, s2| {
                                    intersect2_with_reason(cx, env, reason, loc.dupe(), s1, s2)
                                },
                                x,
                                (first_done.0, rest_done.into_iter().map(|r| r.0).collect()),
                            )
                        }
                    };
                    next(cx, use_op, tool, reason, x)
                }
                [t, rest @ ..] => {
                    let mut new_done_rev = vec![object::Resolved(x)];
                    new_done_rev.extend(done_rev.iter().cloned());
                    let new_done_rev = Vec1::try_from_vec(new_done_rev).unwrap();
                    let resolve_tool = object::ResolveTool::Resolve(object::Resolve::List(
                        rest.iter().duped().collect::<Rc<[_]>>(),
                        new_done_rev,
                        join.clone(),
                    ));
                    recurse(cx, env, use_op, reason, resolve_tool, tool, t.dupe())
                }
            }
        }
    }
}

pub fn interface_slice<'cx>(
    cx: &mut Context<'cx>,
    r: &Reason,
    static_: &Type,
    inst: InstType,
    id: properties::Id,
    include_proto_props: bool,
    dict_polarity_override: Option<Polarity>,
    generics: object::GenericSpreadId,
) -> object::Slice {
    let strictness_kind = inst.strictness_kind;
    let obj_kind = obj_type::obj_kind_from_dicts(
        inst.inst_dicts.to_vec(),
        match &inst.inst_kind {
            InstanceKind::RecordKind { .. } => ObjKind::Exact,
            _ => ObjKind::Inexact,
        },
    );
    let flags = Flags {
        obj_kind,
        react_dro: None,
    };
    let id = if include_proto_props {
        let proto_props = cx.find_props(inst.proto_props.dupe());
        let own_props = cx.find_props(id);
        // A class keeps its constructor in its proto props, but the constructor is not a member
        // of its instances.
        let is_class = matches!(inst.inst_kind, InstanceKind::ClassKind);
        let props = proto_props
            .iter()
            .filter(|(name, _)| !(is_class && name.matches_str("constructor")))
            .chain(own_props.iter())
            .map(|(name, prop)| (name.dupe(), prop.dupe()))
            .collect();
        cx.generate_property_map(props)
    } else {
        id
    };
    object_slice(
        cx,
        Some((static_.dupe(), inst)),
        r,
        id,
        &flags,
        dict_polarity_override,
        false,
        generics,
        strictness_kind,
        ObjLiteral::NonLiteral,
    )
}

pub fn resolve<'cx, A>(
    add_output: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        ErrorMessage<ALoc>,
    ) -> Result<(), FlowJsException>,
    return_: &dyn Fn(&mut Context<'cx>, UseOp, Type) -> Result<A, FlowJsException>,
    next: &dyn Fn(
        &mut Context<'cx>,
        UseOp,
        &object::Tool,
        &Reason,
        Vec1<object::Slice>,
    ) -> Result<A, FlowJsException>,
    recurse: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        UseOp,
        &Reason,
        object::ResolveTool,
        &object::Tool,
        Type,
    ) -> Result<A, FlowJsException>,
    join_outputs: &dyn Fn(&mut Context<'cx>, &Reason, Vec<A>) -> A,
    statics: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        &Reason,
        &Type,
    ) -> Result<Type, FlowJsException>,
    cx: &mut Context<'cx>,
    use_op: UseOp,
    reason: &Reason,
    resolve_tool: object::Resolve,
    tool: &object::Tool,
    t: &Type,
) -> Result<A, FlowJsException> {
    resolve_with_env::<A>(
        add_output,
        return_,
        next,
        recurse,
        join_outputs,
        statics,
        cx,
        &FlowJsEnv::entry(),
        use_op,
        reason,
        resolve_tool,
        tool,
        t,
    )
}

fn resolve_with_env<'cx, A>(
    add_output: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        ErrorMessage<ALoc>,
    ) -> Result<(), FlowJsException>,
    return_: &dyn Fn(&mut Context<'cx>, UseOp, Type) -> Result<A, FlowJsException>,
    next: &dyn Fn(
        &mut Context<'cx>,
        UseOp,
        &object::Tool,
        &Reason,
        Vec1<object::Slice>,
    ) -> Result<A, FlowJsException>,
    recurse: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        UseOp,
        &Reason,
        object::ResolveTool,
        &object::Tool,
        Type,
    ) -> Result<A, FlowJsException>,
    join_outputs: &dyn Fn(&mut Context<'cx>, &Reason, Vec<A>) -> A,
    statics: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        &Reason,
        &Type,
    ) -> Result<Type, FlowJsException>,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason: &Reason,
    resolve_tool: object::Resolve,
    tool: &object::Tool,
    t: &Type,
) -> Result<A, FlowJsException> {
    let dict_polarity_override = object_tool_dict_polarity_override(tool);
    let literal = match tool {
        object::Tool::Spread(deref!((target, _))) => target.literal(),
        object::Tool::SpreadOperand(data) => data.target.literal(),
        object::Tool::ReactConfig(deref!(ObjectToolReactConfigData { literal, .. })) => {
            ObjLiteral::of_literal(*literal)
        }
        _ => ObjLiteral::NonLiteral,
    };
    let generic_t = t;
    let (t_generic_id, t) = {
        fn loop_generic<'cx>(
            cx: &mut Context<'cx>,
            t: &Type,
            ls: object::GenericSpreadId,
        ) -> (object::GenericSpreadId, Type) {
            match t.deref() {
                TypeInner::GenericT(
                    deref!(GenericTData {
                        id,
                        bound,
                        reason,
                        ..
                    }),
                ) => loop_generic(
                    cx,
                    &type_util::mod_reason_of_t(&|_| reason.dupe(), bound),
                    flow_typing_generics::spread_append(&id.make_spread(), &ls),
                ),
                TypeInner::ThisInstanceT(
                    deref!(ThisInstanceTData {
                        reason,
                        instance,
                        is_this,
                        subst_name,
                    }),
                ) => (
                    ls,
                    flow_js_utils::fix_this_instance(
                        cx,
                        reason.dupe(),
                        reason.dupe(),
                        instance,
                        *is_this,
                        subst_name.dupe(),
                    ),
                ),
                _ => (ls, t.dupe()),
            }
        }
        loop_generic(cx, t, flow_typing_generics::spread_empty())
    };
    // A homomorphic mapped type of a primitive is that primitive, as in TypeScript. It keeps
    // the generics of its operand as the mapping does for an object.
    if matches!(resolve_tool, object::Resolve::Next)
        && let Some(kind) = homomorphic_mapping_op_kind(tool)
        && is_primitive(&t)
    {
        let reason = type_util::reason_of_t(&t).dupe();
        return return_(cx, use_op, wrap_generics(reason, kind, t_generic_id, t));
    }
    match t.deref() {
        // An `ExactObjectType` has the props of its inexact upper bound, but is exact.
        TypeInner::NominalT { nominal_type, .. }
            if nominal_type.nominal_id == nominal::Id::ExactObjectType
                && let Some(upper_t) = &nominal_type.upper_t
                && let TypeInner::DefT(r, def_t) = upper_t.deref()
                && let DefTInner::ObjT(obj) = def_t.deref() =>
        {
            let slice = object_slice(
                cx,
                None,
                r,
                obj.props_tmap.dupe(),
                &obj.flags,
                dict_polarity_override,
                false,
                t_generic_id,
                obj.strictness_kind,
                obj.literal,
            );
            let x = Vec1::new(object::Slice {
                exact_object_type: true,
                ..slice
            });
            return resolved(
                next,
                recurse,
                cx,
                env,
                use_op,
                reason,
                resolve_tool,
                tool,
                x,
            );
        }
        TypeInner::DefT(r, def_t) => match def_t.deref() {
            // We extract the props from an ObjT. The statics of a TypeScript class also have the
            // statics they inherit from the superclass in their proto, which we recurse to collect.
            DefTInner::ObjT(obj) => {
                let slice = object_slice(
                    cx,
                    None,
                    r,
                    obj.props_tmap.dupe(),
                    &obj.flags,
                    dict_polarity_override,
                    false,
                    t_generic_id,
                    obj.strictness_kind,
                    obj.literal,
                );
                if flow_js_utils::ts_superclass_of_statics(obj).is_some() {
                    return recurse(
                        cx,
                        env,
                        use_op,
                        reason,
                        object::ResolveTool::Super(
                            slice,
                            Vec::new(),
                            Rc::new(resolve_tool.clone()),
                        ),
                        tool,
                        obj.proto_t.dupe(),
                    );
                }
                let x = Vec1::new(slice);
                return resolved(
                    next,
                    recurse,
                    cx,
                    env,
                    use_op,
                    reason,
                    resolve_tool,
                    tool,
                    x,
                );
            }
            // Interface declarations do not model runtime own-ness, so interface spreads include
            // their prototype properties. We also recurse to collect inherited properties.
            DefTInner::InstanceT(inst_t) => {
                let static_ = &inst_t.static_;
                let super_t = &inst_t.super_;
                let inst = &inst_t.inst;
                let own_props = inst.own_props.dupe();
                let inst_kind = &inst.inst_kind;
                let is_type_spread = matches!(
                    tool.spread_target(),
                    Some(object::spread::Target::Annot { .. })
                );
                let is_typescript_interface_value_spread =
                    matches!(
                        tool.spread_target(),
                        Some(object::spread::Target::Value { .. })
                    ) && inst.strictness_kind.is_typescript_loose();
                let include_proto_props = match inst_kind {
                    InstanceKind::InterfaceKind { .. } => {
                        is_type_operation(tool)
                            || is_type_spread
                            || is_typescript_interface_value_spread
                    }
                    // TypeScript classes are structural, and their methods are members like an
                    // interface's. A spread copies only their own properties, as in TypeScript.
                    InstanceKind::ClassKind => {
                        is_type_operation(tool) && inst.strictness_kind.is_typescript_loose()
                    }
                    InstanceKind::RecordKind { .. } => false,
                };
                let resolve_tool_inner = object::ResolveTool::Super(
                    interface_slice(
                        cx,
                        r,
                        static_,
                        inst.clone(),
                        own_props,
                        include_proto_props,
                        dict_polarity_override,
                        t_generic_id,
                    ),
                    Vec::new(),
                    Rc::new(resolve_tool.clone()),
                );
                return match (tool, inst_kind) {
                    (
                        object::Tool::Spread(_) | object::Tool::SpreadOperand(_),
                        InstanceKind::InterfaceKind { .. },
                    ) if !(is_type_spread || is_typescript_interface_value_spread) => {
                        add_output(
                            cx,
                            env,
                            ErrorMessage::ECannotSpreadInterface(Box::new(
                                ECannotSpreadInterfaceData {
                                    spread_loc: reason.loc().dupe(),
                                    interface: flow_js_utils::type_reference_with_reason_for_error(
                                        &t,
                                        r.dupe(),
                                    ),
                                    use_op: use_op.dupe(),
                                },
                            )),
                        )?;
                        return_(cx, use_op, any_t::error(reason.dupe()))
                    }
                    (
                        object::Tool::Spread(_) | object::Tool::SpreadOperand(_),
                        InstanceKind::RecordKind { .. },
                    ) => recurse(
                        cx,
                        env,
                        use_op,
                        reason,
                        resolve_tool_inner,
                        tool,
                        super_t.dupe(),
                    ),
                    (_, InstanceKind::RecordKind { .. })
                        if let Some(op) = record_banned_type_util_op(tool) =>
                    {
                        let op_loc = {
                            let mut cur = &use_op;
                            loop {
                                match root_of_use_op(cur) {
                                    VirtualRootUseOp::Speculation(inner) => cur = inner,
                                    VirtualRootUseOp::TypeApplication {
                                        type_:
                                            TypeApplicationTarget::Reason(op_reason)
                                            | TypeApplicationTarget::Typeof(
                                                deref!(TypeofApplicationData {
                                                    reason: op_reason,
                                                    ..
                                                }),
                                            ),
                                    } => break op_reason.loc().dupe(),
                                    VirtualRootUseOp::FunCall(deref!(FunCallData { op, .. }))
                                    | VirtualRootUseOp::FunCallMethod(
                                        deref!(FunCallMethodData { op, .. }),
                                    ) => break op.loc().dupe(),
                                    _ => {
                                        break reason
                                            .annot_loc()
                                            .unwrap_or_else(|| reason.def_loc())
                                            .dupe();
                                    }
                                }
                            }
                        };
                        add_output(
                            cx,
                            env,
                            ErrorMessage::ERecordError(RecordErrorKind::RecordBannedTypeUtil {
                                op_loc,
                                op,
                                record: flow_js_utils::type_reference_with_reason_for_error(
                                    &t,
                                    r.dupe(),
                                ),
                            }),
                        )?;
                        return_(cx, use_op, any_t::error(reason.dupe()))
                    }
                    _ => recurse(
                        cx,
                        env,
                        use_op,
                        reason,
                        resolve_tool_inner,
                        tool,
                        super_t.dupe(),
                    ),
                };
            }
            // Statics of a class. TODO: This logic is unfortunately duplicated from the
            // top-level pattern matching against class lower bounds to object-like
            // uses. This duplication should be removed.
            DefTInner::ClassT(i) => {
                let statics_t = statics(cx, env, r, i)?;
                return recurse(
                    cx,
                    env,
                    use_op,
                    reason,
                    object::ResolveTool::Resolve(resolve_tool.clone()),
                    tool,
                    statics_t,
                );
            }
            // Like TypeScript, the properties of a function declared in TypeScript are its
            // statics, such as the members of a namespace merged with it.
            DefTInner::FunT(statics_t, funtype)
                if funtype.strictness_kind.is_typescript_loose() =>
            {
                return recurse(
                    cx,
                    env,
                    use_op,
                    reason,
                    object::ResolveTool::Resolve(resolve_tool.clone()),
                    tool,
                    statics_t.dupe(),
                );
            }
            // `null` and `void` should pass through Partial, Required, $Exact,
            // since we would like e.g. Partial<?Foo> to be equivalent to ?Partial<Foo>
            DefTInner::NullT(_) | DefTInner::VoidT(_) | DefTInner::TsVoidT
                if matches!(
                    tool,
                    object::Tool::Partial
                        | object::Tool::Required
                        | object::Tool::MakeExact
                        | object::Tool::ObjectMap(deref!(ObjectToolObjectMapData { .. }))
                ) =>
            {
                return return_(cx, use_op, t.dupe());
            }
            // Mirroring Object.assign() and {...null} semantics, treat null/void as
            // empty objects.
            DefTInner::NullT(_) | DefTInner::VoidT(_) | DefTInner::TsVoidT => {
                let flags = Flags {
                    obj_kind: ObjKind::Exact,
                    react_dro: None,
                };
                let x = Vec1::new(object::Slice {
                    reason: reason.dupe(),
                    strictness_kind: TypeStrictnessKind::Flow,
                    props: properties::PropertiesMap::new(),
                    flags,
                    frozen: true,
                    generics: t_generic_id,
                    interface: None,
                    literal,
                    exact_object_type: false,
                });
                return resolved(
                    next,
                    recurse,
                    cx,
                    env,
                    use_op,
                    reason,
                    resolve_tool,
                    tool,
                    x,
                );
            }
            // TODO(jmbrown): Investigate if these cases can be used for ReactConfig/ObjecRep/Rest.
            // In principle, we should be able to use it for Rest, but right now
            // `const {x, ...y} = 3;` tries to get `x` from Number.
            // They don't make sense with $ReadOnly's semantics, since $ReadOnly doesn't model
            // copying/spreading an object.
            DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. }
                if tool.spread_target().is_some() =>
            {
                let flags = Flags {
                    obj_kind: ObjKind::Exact,
                    react_dro: None,
                };
                let x = Vec1::new(object::Slice {
                    reason: reason.dupe(),
                    strictness_kind: TypeStrictnessKind::Flow,
                    props: properties::PropertiesMap::new(),
                    flags,
                    frozen: true,
                    generics: t_generic_id,
                    interface: None,
                    literal,
                    exact_object_type: false,
                });
                return resolved(
                    next,
                    recurse,
                    cx,
                    env,
                    use_op,
                    reason,
                    resolve_tool,
                    tool,
                    x,
                );
            }
            // mixed is treated as {readonly [string]: unknown} except in type spread and react config checking, where
            // it's treated as {}. Any JavaScript value may be treated as an object so this is safe.
            //
            // We ought to use {} for everything since it is a more sound representation
            // of `mixed` as an object. The fact that we don't today is technical debt that we should
            // clean up.
            DefTInner::MixedT(_, _) => {
                // TODO(jmbrown): This should be Inexact
                let flags = Flags {
                    obj_kind: ObjKind::Exact,
                    react_dro: None,
                };
                let x = match tool {
                    object::Tool::Spread(_)
                    | object::Tool::SpreadOperand(_)
                    | object::Tool::ObjectRep
                    | object::Tool::ReactConfig(deref!(ObjectToolReactConfigData { .. })) => {
                        Vec1::new(object::Slice {
                            reason: reason.dupe(),
                            strictness_kind: TypeStrictnessKind::Flow,
                            props: properties::PropertiesMap::new(),
                            flags,
                            frozen: true,
                            generics: t_generic_id.clone(),
                            interface: None,
                            literal,
                            exact_object_type: false,
                        })
                    }
                    _ => {
                        let flags = Flags {
                            obj_kind: ObjKind::indexed(DictType {
                                dict_name: None,
                                key: str_module_t::make(r.dupe()),
                                value: t.dupe(),
                                dict_polarity: Polarity::Positive,
                                entry_loc: None,
                            }),
                            react_dro: None,
                        };
                        Vec1::new(object::Slice {
                            reason: reason.dupe(),
                            strictness_kind: TypeStrictnessKind::Flow,
                            props: properties::PropertiesMap::new(),
                            flags,
                            frozen: true,
                            generics: t_generic_id.clone(),
                            interface: None,
                            literal,
                            exact_object_type: false,
                        })
                    }
                };
                return resolved(
                    next,
                    recurse,
                    cx,
                    env,
                    use_op,
                    reason,
                    resolve_tool,
                    tool,
                    x,
                );
            }
            DefTInner::ArrT(arr) => match arr.deref() {
                ArrType::ArrayAT(
                    deref!(ArrayATData {
                        elem_t,
                        react_dro,
                        ..
                    }),
                )
                | ArrType::ROArrayAT(
                    deref!(ROArrayATData {
                        elem_t,
                        react_dro,
                        ..
                    }),
                ) if matches!(tool, object::Tool::ReadOnly) => {
                    return return_(
                        cx,
                        use_op,
                        Type::new(TypeInner::DefT(
                            r.dupe(),
                            DefT::new(DefTInner::ArrT(Rc::new(ArrType::ROArrayAT(Box::new(
                                ROArrayATData {
                                    elem_t: elem_t.dupe(),
                                    react_dro: react_dro.clone(),
                                    literal: arr.literal(),
                                },
                            ))))),
                        )),
                    );
                }
                // `Partial` and `Required` map the element of an array as TypeScript's homomorphic
                // mapped types do: an element may be `undefined` under `Partial`, and is not under
                // `Required`, since reading an array element is implicitly optional.
                ArrType::ArrayAT(
                    deref!(ArrayATData {
                        elem_t,
                        react_dro,
                        ..
                    }),
                )
                | ArrType::ROArrayAT(
                    deref!(ROArrayATData {
                        elem_t,
                        react_dro,
                        ..
                    }),
                ) if matches!(tool, object::Tool::Partial | object::Tool::Required) => {
                    let elem_t = if matches!(tool, object::Tool::Partial) {
                        type_util::union_of_ts(
                            type_util::reason_of_t(elem_t).dupe(),
                            vec![
                                elem_t.dupe(),
                                void::why(type_util::reason_of_t(elem_t).dupe()),
                            ],
                            None,
                        )
                    } else {
                        crate::flow_js::filter_optional_with_env(cx, env, reason, elem_t)?
                    };
                    let arrtype = match arr.deref() {
                        ArrType::ArrayAT(
                            deref!(ArrayATData {
                                strictness_kind,
                                ..
                            }),
                        ) => ArrType::ArrayAT(Box::new(ArrayATData {
                            elem_t,
                            tuple_view: None,
                            react_dro: react_dro.clone(),
                            strictness_kind: *strictness_kind,
                            literal: arr.literal(),
                            fresh: arr.fresh(),
                        })),
                        _ => ArrType::ROArrayAT(Box::new(ROArrayATData {
                            elem_t,
                            react_dro: react_dro.clone(),
                            literal: arr.literal(),
                        })),
                    };
                    return return_(
                        cx,
                        use_op,
                        Type::new(TypeInner::DefT(
                            r.dupe(),
                            DefT::new(DefTInner::ArrT(Rc::new(arrtype))),
                        )),
                    );
                }
                ArrType::TupleAT(
                    deref!(TupleATData {
                        elem_t,
                        elements,
                        arity,
                        inexact,
                        rest,
                        react_dro,
                        strictness_kind,
                        ..
                    }),
                ) if matches!(tool, object::Tool::ReadOnly) => {
                    let read_only = |elem: &TupleElement| TupleElement {
                        t: elem.t.dupe(),
                        name: elem.name.clone(),
                        polarity: Polarity::Positive,
                        optional: elem.optional,
                        reason: elem.reason.dupe(),
                    };
                    let elements: Vec<TupleElement> = elements.iter().map(read_only).collect();
                    return return_(
                        cx,
                        use_op,
                        Type::new(TypeInner::DefT(
                            r.dupe(),
                            DefT::new(DefTInner::ArrT(Rc::new(ArrType::TupleAT(Box::new(
                                TupleATData {
                                    elem_t: elem_t.dupe(),
                                    elements: elements.into(),
                                    arity: *arity,
                                    inexact: *inexact,
                                    rest: rest.as_ref().map(read_only),
                                    react_dro: react_dro.clone(),
                                    strictness_kind: *strictness_kind,
                                    literal: arr.literal(),
                                    fresh: arr.fresh(),
                                },
                            ))))),
                        )),
                    );
                }
                ArrType::TupleAT(
                    deref!(TupleATData {
                        elem_t,
                        elements,
                        arity,
                        inexact,
                        rest,
                        react_dro,
                        strictness_kind,
                        ..
                    }),
                ) if matches!(tool, object::Tool::Partial) => {
                    let elements: Vec<TupleElement> = elements
                        .iter()
                        .map(|elem| TupleElement {
                            optional: true,
                            ..elem.clone()
                        })
                        .collect();
                    // Each element of the rest element may be `undefined`.
                    let rest = rest.as_ref().map(|elem| TupleElement {
                        t: type_util::union_of_ts(
                            elem.reason.dupe(),
                            vec![elem.t.dupe(), void::why(elem.reason.dupe())],
                            None,
                        ),
                        ..elem.clone()
                    });
                    let elem_t = type_util::union_of_ts(
                        type_util::reason_of_t(elem_t).dupe(),
                        elements
                            .iter()
                            .chain(&rest)
                            .map(|elem| type_util::slot_value_t(&elem.t, elem.optional))
                            .collect(),
                        None,
                    );
                    let (_, num_total) = arity;
                    let arity = (0, *num_total);
                    return return_(
                        cx,
                        use_op,
                        Type::new(TypeInner::DefT(
                            r.dupe(),
                            DefT::new(DefTInner::ArrT(Rc::new(ArrType::TupleAT(Box::new(
                                TupleATData {
                                    elem_t,
                                    elements: elements.into(),
                                    arity,
                                    inexact: *inexact,
                                    rest,
                                    react_dro: react_dro.clone(),
                                    strictness_kind: *strictness_kind,
                                    literal: arr.literal(),
                                    fresh: arr.fresh(),
                                },
                            ))))),
                        )),
                    );
                }
                ArrType::TupleAT(
                    deref!(TupleATData {
                        elem_t,
                        elements,
                        arity,
                        inexact,
                        rest,
                        react_dro,
                        strictness_kind,
                        ..
                    }),
                ) if matches!(tool, object::Tool::Required) => {
                    let elements: Vec<TupleElement> = elements
                        .iter()
                        .map(|elem| TupleElement {
                            optional: false,
                            ..elem.clone()
                        })
                        .collect();
                    let rest = rest
                        .as_ref()
                        .map(|elem| {
                            Ok::<TupleElement, FlowJsException>(TupleElement {
                                t: crate::flow_js::filter_optional_with_env(
                                    cx, env, reason, &elem.t,
                                )?,
                                ..elem.clone()
                            })
                        })
                        .transpose()?;
                    let elem_t = type_util::union_of_ts(
                        type_util::reason_of_t(elem_t).dupe(),
                        elements
                            .iter()
                            .chain(&rest)
                            .map(|elem| elem.t.dupe())
                            .collect(),
                        None,
                    );
                    let (_, num_total) = arity;
                    let arity = (*num_total, *num_total);
                    return return_(
                        cx,
                        use_op,
                        Type::new(TypeInner::DefT(
                            r.dupe(),
                            DefT::new(DefTInner::ArrT(Rc::new(ArrType::TupleAT(Box::new(
                                TupleATData {
                                    elem_t,
                                    elements: elements.into(),
                                    arity,
                                    inexact: *inexact,
                                    rest,
                                    react_dro: react_dro.clone(),
                                    strictness_kind: *strictness_kind,
                                    literal: arr.literal(),
                                    fresh: arr.fresh(),
                                },
                            ))))),
                        )),
                    );
                }
                _ => {}
            },
            DefTInner::EmptyT => {
                return return_(cx, use_op, empty_t::make(r.dupe()));
            }
            _ => {}
        },
        // Resolve each member of a union.
        TypeInner::UnionT(union_reason, rep) => {
            let union_loc = union_reason.loc().dupe();
            let members_filtered =
                flow_typing_visitors::type_mapper::union_flatten(cx, rep.members_iter().duped());
            match resolve_tool {
                // A homomorphic mapped type distributes over a union, as in TypeScript.
                object::Resolve::Next
                    if homomorphic_mapping_op_kind(tool).is_some()
                        && !members_filtered.is_empty() =>
                {
                    let outputs = members_filtered
                        .iter()
                        .map(|t| {
                            recurse(
                                cx,
                                env,
                                use_op.dupe(),
                                reason,
                                object::ResolveTool::Resolve(object::Resolve::Next),
                                tool,
                                t.dupe(),
                            )
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    return Ok(join_outputs(cx, reason, outputs));
                }
                // A union that the intersection being resolved was already distributed over:
                // `(A | B) & (A | B)` is `A | B`, so it adds nothing to the member chosen from it.
                object::Resolve::List(todo, done_rev, join)
                    if join.1 == object::JoinOp::And
                        && join
                            .2
                            .iter()
                            .any(|distributed| distributed.same_source(rep)) =>
                {
                    let (object::Resolved(x), done_rev) = done_rev.split_off_first();
                    let resolve_tool = match (
                        Vec1::try_from_vec(done_rev),
                        Vec1::try_from_vec(todo.to_vec()),
                    ) {
                        (Ok(done_rev), _) => object::Resolve::List(todo, done_rev, join),
                        (Err(_), Ok(todo)) => object::Resolve::List0(todo, join),
                        (Err(_), Err(_)) => object::Resolve::Next,
                    };
                    return resolved(
                        next,
                        recurse,
                        cx,
                        env,
                        use_op,
                        reason,
                        resolve_tool,
                        tool,
                        x,
                    );
                }
                // A union that is a member of an intersection being resolved: each of its members
                // goes on with the intersection.
                object::Resolve::List0(_, object::Join(_, object::JoinOp::And, _))
                | object::Resolve::List(_, _, object::Join(_, object::JoinOp::And, _))
                    if !members_filtered.is_empty() =>
                {
                    let distributing = |object::Join(loc, op, distributed): object::Join| {
                        object::Join(loc, op, distributed.iter().chain([rep]).duped().collect())
                    };
                    let resolve_tool = match resolve_tool {
                        object::Resolve::List0(types, join) => {
                            object::Resolve::List0(types, distributing(join))
                        }
                        object::Resolve::List(todo, done_rev, join) => {
                            object::Resolve::List(todo, done_rev, distributing(join))
                        }
                        object::Resolve::Next => object::Resolve::Next,
                    };
                    let outputs = members_filtered
                        .iter()
                        .map(|t| {
                            recurse(
                                cx,
                                env,
                                use_op.dupe(),
                                reason,
                                object::ResolveTool::Resolve(resolve_tool.clone()),
                                tool,
                                t.dupe(),
                            )
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    return Ok(join_outputs(cx, reason, outputs));
                }
                // A union that is a member of a union being resolved: its members join that union.
                object::Resolve::List0(types, join)
                    if let [t_first, rest @ ..] = members_filtered.as_slice() =>
                {
                    let types =
                        Vec1::try_from_vec(rest.iter().chain(types.iter()).duped().collect())
                            .expect("should be non-empty, as the pending members are");
                    return recurse(
                        cx,
                        env,
                        use_op,
                        reason,
                        object::ResolveTool::Resolve(object::Resolve::List0(types, join)),
                        tool,
                        t_first.dupe(),
                    );
                }
                object::Resolve::List(todo, done_rev, join)
                    if let [t_first, rest @ ..] = members_filtered.as_slice() =>
                {
                    return recurse(
                        cx,
                        env,
                        use_op,
                        reason,
                        object::ResolveTool::Resolve(object::Resolve::List(
                            rest.iter().chain(todo.iter()).duped().collect(),
                            done_rev,
                            join,
                        )),
                        tool,
                        t_first.dupe(),
                    );
                }
                _ => {}
            }
            let tool = match tool {
                object::Tool::Spread(deref!((options, state))) => {
                    let mut state = state.clone();
                    state.union_t = Some(t.dupe());
                    object::Tool::Spread(Box::new((options.clone(), state)))
                }
                object::Tool::SpreadOperand(data) => {
                    let mut data = (**data).clone();
                    data.union_t = Some(t.dupe());
                    object::Tool::SpreadOperand(Box::new(data))
                }
                _ => tool.clone(),
            };

            return match members_filtered.as_slice() {
                [] => return_(cx, use_op, empty_t::make(union_reason.dupe())),
                [t_only] => recurse(
                    cx,
                    env,
                    use_op,
                    reason,
                    object::ResolveTool::Resolve(object::Resolve::Next),
                    &tool,
                    t_only.dupe(),
                ),
                [t_first, rest @ ..] => {
                    let rest_vec1 = Vec1::try_from_vec(rest.to_vec()).unwrap();
                    let resolve_tool_new = object::ResolveTool::Resolve(object::Resolve::List0(
                        rest_vec1,
                        object::Join(union_loc, object::JoinOp::Or, Rc::from([])),
                    ));
                    recurse(
                        cx,
                        env,
                        use_op,
                        reason,
                        resolve_tool_new,
                        &tool,
                        t_first.dupe(),
                    )
                }
            };
        }
        // Resolve each member of an intersection. A member of a generic's bound is resolved as
        // seen through the generic, so that the generic's identity stays on its slices.
        TypeInner::IntersectionT(intersection_reason, rep) => {
            let intersection_loc = intersection_reason.loc().dupe();
            let mut members = rep
                .members_iter()
                .map(|member| with_innermost_bound(generic_t, member.dupe()));
            let t_first = members.next().unwrap();
            match resolve_tool {
                // An intersection that is a member of an intersection being resolved: its members
                // join that intersection.
                object::Resolve::List0(types, join @ object::Join(_, object::JoinOp::And, _)) => {
                    let types = Vec1::try_from_vec(members.chain(types.iter().duped()).collect())
                        .expect("should be non-empty, as an intersection has two members");
                    return recurse(
                        cx,
                        env,
                        use_op,
                        reason,
                        object::ResolveTool::Resolve(object::Resolve::List0(types, join)),
                        tool,
                        t_first,
                    );
                }
                object::Resolve::List(
                    todo,
                    done_rev,
                    join @ object::Join(_, object::JoinOp::And, _),
                ) => {
                    return recurse(
                        cx,
                        env,
                        use_op,
                        reason,
                        object::ResolveTool::Resolve(object::Resolve::List(
                            members.chain(todo.iter().duped()).collect(),
                            done_rev,
                            join,
                        )),
                        tool,
                        t_first,
                    );
                }
                _ => {}
            }
            let todo: Vec<Type> = members.collect();
            let resolve_tool_new = object::ResolveTool::Resolve(object::Resolve::List0(
                Vec1::try_from_vec(todo).unwrap(),
                object::Join(intersection_loc, object::JoinOp::And, Rc::from([])),
            ));
            let output = recurse(
                cx,
                env,
                use_op.dupe(),
                reason,
                resolve_tool_new,
                tool,
                t_first,
            )?;

            // An intersection that is a member of a union being resolved is resolved on its own
            // above, and the union goes on with its other members.
            let others = match resolve_tool {
                object::Resolve::List0(types, join @ object::Join(_, object::JoinOp::Or, _)) => {
                    let (t, types) = types.split_off_first();
                    let resolve_tool = match Vec1::try_from_vec(types) {
                        Ok(types) => object::Resolve::List0(types, join),
                        Err(_) => object::Resolve::Next,
                    };
                    Some(recurse(
                        cx,
                        env,
                        use_op,
                        reason,
                        object::ResolveTool::Resolve(resolve_tool),
                        tool,
                        t,
                    )?)
                }
                object::Resolve::List(
                    todo,
                    done_rev,
                    join @ object::Join(_, object::JoinOp::Or, _),
                ) => Some(match &*todo {
                    [] => {
                        let (object::Resolved(x), done_rev) = done_rev.split_off_first();
                        let resolve_tool = match Vec1::try_from_vec(done_rev) {
                            Ok(done_rev) => object::Resolve::List(Rc::from([]), done_rev, join),
                            Err(_) => object::Resolve::Next,
                        };
                        resolved(
                            next,
                            recurse,
                            cx,
                            env,
                            use_op,
                            reason,
                            resolve_tool,
                            tool,
                            x,
                        )?
                    }
                    [t, rest @ ..] => recurse(
                        cx,
                        env,
                        use_op,
                        reason,
                        object::ResolveTool::Resolve(object::Resolve::List(
                            rest.iter().duped().collect(),
                            done_rev,
                            join,
                        )),
                        tool,
                        t.dupe(),
                    )?,
                }),
                _ => None,
            };
            return Ok(match others {
                Some(others) => join_outputs(cx, reason, vec![output, others]),
                None => output,
            });
        }
        // Propagate any.
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
            return return_(cx, use_op, flow_js_utils::any_result(&t, reason.dupe()));
        }
        _ => {}
    }
    // Other types have reasonable object representations that may be added as
    // new uses of the object kit resolution code is found.
    match tool {
        object::Tool::MakeExact => {
            add_output(
                cx,
                env,
                ErrorMessage::EUnsupportedExact(Box::new(EUnsupportedExactData {
                    loc: exact_op_loc(&use_op, reason),
                    value_loc: type_util::ref_loc_of_t(&t).dupe(),
                    value_desc: flow_js_utils::type_or_type_desc_for_error(&t),
                })),
            )?;
        }
        _ => {
            let operand_loc = match tool {
                object::Tool::Spread(deref!((_, state))) => state.curr_operand_loc.as_ref(),
                object::Tool::SpreadOperand(data) => data.state.curr_operand_loc.as_ref(),
                _ => None,
            };
            let (loc, operand_loc) = match root_use_op_unwrapping_speculation(&use_op) {
                VirtualRootUseOp::UnknownUse => {
                    (operand_loc.unwrap_or_else(|| reason.loc()).dupe(), None)
                }
                VirtualRootUseOp::ObjectSpread { .. } => {
                    (type_util::reason_of_t(&t).loc().dupe(), operand_loc.duped())
                }
                _ => (type_util::reason_of_t(&t).loc().dupe(), None),
            };
            add_output(
                cx,
                env,
                ErrorMessage::EInvalidObjectKit(Box::new(EInvalidObjectKitData {
                    loc,
                    operand_loc,
                    value: flow_js_utils::type_reference_for_error(&t),
                    use_op: use_op.clone(),
                    requirement: if matches!(tool, object::Tool::ReadOnly) {
                        LowerRequirement::ObjectOrArrayOrTuple
                    } else {
                        LowerRequirement::Object
                    },
                })),
            )?;
        }
    }
    return_(cx, use_op, any_t::error(reason.dupe()))
}

pub fn super_<'cx, A>(
    return_: &dyn Fn(&mut Context<'cx>, UseOp, Type) -> Result<A, FlowJsException>,
    next: &dyn Fn(
        &mut Context<'cx>,
        UseOp,
        &object::Tool,
        &Reason,
        Vec1<object::Slice>,
    ) -> Result<A, FlowJsException>,
    recurse: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        UseOp,
        &Reason,
        object::ResolveTool,
        &object::Tool,
        Type,
    ) -> Result<A, FlowJsException>,
    statics: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        &Reason,
        &Type,
    ) -> Result<Type, FlowJsException>,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason: &Reason,
    resolve_tool: object::Resolve,
    tool: &object::Tool,
    acc: object::Slice,
    mut pending: Vec<Type>,
    t: &Type,
) -> Result<A, FlowJsException> {
    let finish = |cx: &mut Context<'cx>, use_op, acc, mut pending: Vec<Type>| match pending.pop() {
        Some(base) => recurse(
            cx,
            env,
            use_op,
            reason,
            object::ResolveTool::Super(acc, pending, Rc::new(resolve_tool.clone())),
            tool,
            base,
        ),
        None => resolved(
            next,
            recurse,
            cx,
            env,
            use_op,
            reason,
            resolve_tool.clone(),
            tool,
            Vec1::new(acc),
        ),
    };
    match t.deref() {
        TypeInner::IntersectionT(_, rep) => {
            let bases: Vec<Type> = rep.members_iter().duped().collect();
            pending.extend(bases.into_iter().rev());
            finish(cx, use_op, acc, pending)
        }
        TypeInner::DefT(r, def_t) => {
            let (slice, super_t) = match def_t.deref() {
                DefTInner::InstanceT(inst_t) => {
                    let inst = &inst_t.inst;
                    let include_proto_props = match inst.inst_kind {
                        InstanceKind::InterfaceKind { .. } => {
                            tool.spread_target().is_some() || is_type_operation(tool)
                        }
                        InstanceKind::ClassKind => {
                            is_type_operation(tool) && inst.strictness_kind.is_typescript_loose()
                        }
                        InstanceKind::RecordKind { .. } => false,
                    };
                    (
                        interface_slice(
                            cx,
                            r,
                            &inst_t.static_,
                            inst.clone(),
                            inst.own_props.dupe(),
                            include_proto_props,
                            object_tool_dict_polarity_override(tool),
                            flow_typing_generics::spread_empty(),
                        ),
                        Some(inst_t.super_.dupe()),
                    )
                }
                DefTInner::ObjT(obj) => (
                    object_slice(
                        cx,
                        None,
                        r,
                        obj.props_tmap.dupe(),
                        &obj.flags,
                        object_tool_dict_polarity_override(tool),
                        false,
                        flow_typing_generics::spread_empty(),
                        obj.strictness_kind,
                        obj.literal,
                    ),
                    flow_js_utils::ts_superclass_of_statics(obj).map(|_| obj.proto_t.dupe()),
                ),
                // The statics a TypeScript class inherits from its superclass.
                DefTInner::ClassT(i) => {
                    let statics_t = statics(cx, env, r, i)?;
                    return recurse(
                        cx,
                        env,
                        use_op,
                        reason,
                        object::ResolveTool::Super(acc, pending, Rc::new(resolve_tool)),
                        tool,
                        statics_t,
                    );
                }
                _ => return finish(cx, use_op, acc, pending),
            };
            let (props, flags, frozen, generics) = intersect_slice_contents(
                cx,
                &ObjectKitInheritance(ObjectKitIntersection {
                    env,
                    reason: &acc.reason,
                }),
                &acc,
                &slice,
            );
            // The members of a TypeScript class make up the whole result, which has no
            // prototype (see `mk_object_type`), so a Flow superclass's prototype does not come
            // back through its interface. Otherwise keep the superclass's `static_`/`proto_props`
            // and inherit missing call/construct signatures, while preserving only the derived
            // type's `sliced_origin` (and clearing `class_id`/`class_name`/`type_args` so an
            // anonymous subclass is not attributed to its superclass).
            let interface = match (&acc.interface, slice.interface) {
                (Some((_, inst)), _)
                    if matches!(inst.inst_kind, InstanceKind::ClassKind)
                        && inst.strictness_kind.is_typescript_loose() =>
                {
                    acc.interface
                }
                (Some((_, acc_inst)), Some((slice_static, slice_inst))) => {
                    let sliced_origin = sliced_interface_source(acc_inst);
                    Some((
                        slice_static,
                        InstType::new(InstTypeInner {
                            class_id: flow_aloc::ALocId::none(),
                            class_name: None,
                            type_args: Rc::from([]),
                            inst_call_t: acc_inst.inst_call_t.or(slice_inst.inst_call_t),
                            inst_construct_t: acc_inst
                                .inst_construct_t
                                .or(slice_inst.inst_construct_t),
                            sliced_origin,
                            ..(*slice_inst).clone()
                        }),
                    ))
                }
                (_, slice_interface) => slice_interface.or(acc.interface),
            };
            let acc = object::Slice {
                reason: acc.reason.dupe(),
                strictness_kind: acc.strictness_kind.join(slice.strictness_kind),
                props,
                flags,
                frozen,
                generics,
                interface,
                literal: acc.literal,
                exact_object_type: false,
            };
            match super_t {
                Some(base) => recurse(
                    cx,
                    env,
                    use_op,
                    reason,
                    object::ResolveTool::Super(acc, pending, Rc::new(resolve_tool)),
                    tool,
                    base,
                ),
                None => finish(cx, use_op, acc, pending),
            }
        }
        TypeInner::AnyT(_, src) => {
            return_(cx, use_op, Type::new(TypeInner::AnyT(reason.dupe(), *src)))
        }
        TypeInner::PlaceholderT(_) => {
            return_(cx, use_op, flow_js_utils::any_result(t, reason.dupe()))
        }
        _ => finish(cx, use_op, acc, pending),
    }
}

pub fn mk_variance(variance: MappedTypeVariance, prop_polarity: Polarity) -> Polarity {
    match variance {
        MappedTypeVariance::KeepVariance => prop_polarity,
        MappedTypeVariance::OverrideVariance(pol) => pol,
        MappedTypeVariance::RemoveVariance(pol) => {
            if prop_polarity == pol {
                Polarity::Neutral
            } else {
                prop_polarity
            }
        }
    }
}

/// The declared type of a mapped type's property, and whether it is optional. The mapped type,
/// declared with `strictness_kind`, applies its property type to the key.
pub fn mk_mapped_prop_type<'cx>(
    cx: &mut Context<'cx>,
    filter_optional: &dyn Fn(&mut Context<'cx>, Type) -> Result<Type, FlowJsException>,
    use_op: &UseOp,
    mapped_type_optionality: &MappedTypeOptionality,
    poly_prop: &Type,
    key_t: Type,
    prop_optional: bool,
    strictness_kind: TypeStrictnessKind,
) -> Result<(Type, bool), FlowJsException> {
    // We persist the original use_op here so that errors involving the typeapp are positioned
    // at the use site and not the typeapp site
    let t = type_util::typeapp_with_use_op(
        true,
        false,
        type_util::reason_of_t(poly_prop).dupe(),
        use_op.dupe(),
        poly_prop.dupe(),
        vec![key_t],
        strictness_kind,
    );
    match mapped_type_optionality {
        MappedTypeOptionality::MakeOptional => Ok((t, true)),
        MappedTypeOptionality::RemoveOptional => {
            if prop_optional {
                Ok((filter_optional(cx, t)?, false))
            } else {
                Ok((t, false))
            }
        }
        MappedTypeOptionality::KeepOptionality => Ok((t, prop_optional)),
    }
}

/* Per-source-key dispatch produced by [object_kit.rs] when a mapped type carries a [name_type]
 * (the TS `as` clause). For each source key, [dest_names] lists the substituted destination
 * names (singleton-string/numeric); [indexer_keys] lists the substituted name types that should
 * contribute to the output indexer (e.g. [string], [number], [symbol]). */
#[derive(Debug, Clone)]
pub struct PerSourceDispatch {
    pub dest_names: Vec<(Name, Reason)>,
    pub indexer_keys: Vec<Type>,
}

/* What to do with the source object's indexer (the `(None, ObjKind::Indexed(dict_t))` arm). */
#[derive(Debug, Clone)]
pub enum SourceIndexerRemap {
    DropSourceIndexer,
    KeepSourceIndexerKey(Type),
}

/// Partition mapped-type indexer keys into broad primitive/universal domains
/// (`any`, `number`, `string`, `symbol`) kept as separate indexers, and all
/// remaining keys (such as numeric literal unions `0 | 1 | ...`, opaque types,
/// or template literals) combined into a single union-keyed indexer after
/// dropping keys already subsumed by a non-`any` broad domain.
pub(crate) fn group_mapped_type_indexer_keys(reason: &Reason, indexers: &[Type]) -> Vec<Type> {
    if indexers.len() <= 1 {
        return indexers.to_vec();
    }
    let mut broad: Vec<Type> = Vec::new();
    let mut rest: Vec<&Type> = Vec::new();
    for key_t in indexers {
        let is_broad = matches!(key_t.deref(), TypeInner::AnyT(_, _))
            || matches!(
                key_t.deref(),
                TypeInner::DefT(_, d)
                    if matches!(
                        d.deref(),
                        DefTInner::NumGeneralT(Literal::AnyLiteral)
                            | DefTInner::StrGeneralT(Literal::AnyLiteral)
                            | DefTInner::SymbolT
                    )
            );
        if !is_broad {
            rest.push(key_t);
            continue;
        }
        let key_any = matches!(key_t.deref(), TypeInner::AnyT(_, _));
        let mut replaced = false;
        let mut covered = false;
        for existing in &mut broad {
            let ex_any = matches!(existing.deref(), TypeInner::AnyT(_, _));
            if key_any != ex_any {
                continue;
            }
            if key_any || flow_js_utils::annot_key_subtype(key_t, existing) {
                covered = true;
                break;
            }
            if flow_js_utils::annot_key_subtype(existing, key_t) {
                *existing = key_t.dupe();
                replaced = true;
                break;
            }
        }
        if !covered && !replaced {
            broad.push(key_t.dupe());
        }
    }
    let other_keys: Vec<Type> = rest
        .into_iter()
        .filter(|t| {
            !broad.iter().any(|b| {
                !matches!(b.deref(), TypeInner::AnyT(_, _))
                    && flow_js_utils::annot_key_subtype(t, b)
            })
        })
        .duped()
        .collect();
    if !other_keys.is_empty() {
        let other = match other_keys.as_slice() {
            [k] => k.dupe(),
            _ => type_util::union_of_ts(reason.dupe(), other_keys, None),
        };
        broad.push(other);
    }
    broad
}

#[derive(Debug, Clone)]
pub struct NameRemap {
    pub per_source: BTreeMap<Name, PerSourceDispatch>,
    /* Source dicts (when `(None, ObjKind::Indexed(_))`) remaps, parallel to the source's indexers. */
    pub source_indexers: Vec<SourceIndexerRemap>,
    /* Pairs of `(original_xs_key, substituted_dest_key)` derived from the "indexer side" of
     * `selected_keys` (`xs` in `Some((named, xs))`). */
    pub selected_xs_keys: Vec<(Type, Type)>,
}

/* The greatest lower bound on the access lattice: the result must satisfy every contributor's
 * contract. Positive (readonly) and Negative (write-only) are restrictions of Neutral
 * (invariant), so when one contributor is restricted the merged property must inherit that
 * restriction. The Positive/Negative case has no satisfying solution (one demands read-only,
 * the other write-only); we conservatively fall through to Neutral, but in practice mapped
 * types don't produce write-only fields so this case is unreachable. */
pub fn mapped_type_meet_polarity(p1: Polarity, p2: Polarity) -> Polarity {
    match (p1, p2) {
        (Polarity::Positive, Polarity::Positive) => Polarity::Positive,
        (Polarity::Negative, Polarity::Negative) => Polarity::Negative,
        (Polarity::Neutral, Polarity::Neutral) => Polarity::Neutral,
        (Polarity::Positive, Polarity::Neutral) | (Polarity::Neutral, Polarity::Positive) => {
            Polarity::Positive
        }
        (Polarity::Negative, Polarity::Neutral) | (Polarity::Neutral, Polarity::Negative) => {
            Polarity::Negative
        }
        (Polarity::Positive, Polarity::Negative) | (Polarity::Negative, Polarity::Positive) => {
            Polarity::Neutral
        }
    }
}

pub(crate) fn merge_mapped_indexer_entries<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    entries: Vec<(Type, Type, Type, Polarity)>,
) -> Vec<DictType> {
    let is_broad_key = |key_t: &Type| -> bool {
        matches!(key_t.deref(), TypeInner::AnyT(_, _))
            || matches!(
                key_t.deref(),
                TypeInner::DefT(_, d)
                    if matches!(
                        d.deref(),
                        DefTInner::NumGeneralT(Literal::AnyLiteral)
                            | DefTInner::StrGeneralT(Literal::AnyLiteral)
                            | DefTInner::SymbolT
                    )
            )
    };
    let mut broad: Vec<(DictType, bool)> = Vec::new();
    let mut rest: Vec<(Type, Type, Polarity, bool)> = Vec::new();
    for (orig_key, key, value, dict_polarity) in entries {
        let non_identity = !slice_keys_equiv(cx, env, &orig_key, &key);
        if !is_broad_key(&key) {
            rest.push((key, value, dict_polarity, non_identity));
            continue;
        }
        let mut merged = false;
        for (existing, existing_non_identity) in broad.iter_mut() {
            if slice_keys_equiv(cx, env, &existing.key, &key) {
                existing.value = type_util::union_of_ts(
                    reason.dupe(),
                    vec![existing.value.dupe(), value.dupe()],
                    None,
                );
                existing.dict_polarity =
                    mapped_type_meet_polarity(existing.dict_polarity, dict_polarity);
                *existing_non_identity |= non_identity;
                merged = true;
                break;
            }
        }
        if !merged {
            broad.push((
                DictType {
                    dict_name: None,
                    key,
                    value,
                    dict_polarity,
                    entry_loc: None,
                },
                non_identity,
            ));
        }
    }
    // Fold non-broad keys into any covering non-`any` broad dict (unioning values), and collapse
    // all remaining non-broad entries into a single union-keyed dict so disjoint template-literal
    // or opaque keys stay reflexive under subtyping.
    let mut uncovered_keys: Vec<Type> = Vec::new();
    let mut uncovered_vals: Vec<Type> = Vec::new();
    let mut uncovered_pol: Option<Polarity> = None;
    let mut uncovered_ni = false;
    for (key, value, pol, ni) in rest {
        let mut covered_by_broad = false;
        for (b_dict, b_ni) in broad.iter_mut() {
            if !matches!(b_dict.key.deref(), TypeInner::AnyT(_, _))
                && flow_js_utils::annot_key_subtype(&key, &b_dict.key)
            {
                b_dict.value = type_util::union_of_ts(
                    reason.dupe(),
                    vec![b_dict.value.dupe(), value.dupe()],
                    None,
                );
                b_dict.dict_polarity = mapped_type_meet_polarity(b_dict.dict_polarity, pol);
                *b_ni |= ni;
                covered_by_broad = true;
            }
        }
        if !covered_by_broad {
            uncovered_keys.push(key);
            uncovered_vals.push(value);
            uncovered_pol = Some(match uncovered_pol {
                None => pol,
                Some(p) => mapped_type_meet_polarity(p, pol),
            });
            uncovered_ni |= ni;
        }
    }
    if !uncovered_keys.is_empty() {
        let key = match uncovered_keys.as_slice() {
            [k] => k.dupe(),
            _ => type_util::union_of_ts(reason.dupe(), uncovered_keys, None),
        };
        let value = match uncovered_vals.as_slice() {
            [v] => v.dupe(),
            _ => type_util::union_of_ts(reason.dupe(), uncovered_vals, None),
        };
        broad.push((
            DictType {
                dict_name: None,
                key,
                value,
                dict_polarity: uncovered_pol.unwrap_or(Polarity::Neutral),
                entry_loc: None,
            },
            uncovered_ni,
        ));
    }
    let orig_vals: Vec<(Type, Type, Polarity, bool)> = broad
        .iter()
        .map(|(d, ni)| (d.key.dupe(), d.value.dupe(), d.dict_polarity, *ni))
        .collect();
    for (i, (di, ni_i)) in broad.iter_mut().enumerate() {
        for (j, (kj, vj, pj, ni_j)) in orig_vals.iter().enumerate() {
            if i != j
                && (*ni_i || *ni_j)
                && slice_key_sub(&di.key, kj)
                && !slice_key_sub(kj, &di.key)
            {
                di.value =
                    type_util::union_of_ts(reason.dupe(), vec![di.value.dupe(), vj.dupe()], None);
                di.dict_polarity = mapped_type_meet_polarity(di.dict_polarity, *pj);
            }
        }
    }
    broad.into_iter().map(|(d, _)| d).collect()
}

/* Merge two field props from the same destination key — used when multiple source keys remap to
 * the same destination, or when a source key remaps to multiple names that collide. The merged
 * property is optional if any contributor is. */
pub fn merge_field(
    reason: &Reason,
    existing: Option<&Property>,
    incoming: &Property,
) -> Option<Property> {
    match existing {
        None => Some(incoming.dupe()),
        Some(existing_prop) => {
            match (existing_prop.deref(), incoming.deref()) {
                (
                    PropertyInner::Field(FieldData {
                        preferred_def_locs: pl1,
                        key_loc: kl1,
                        type_: t1,
                        polarity: p1,
                        optional: opt1,
                    }),
                    PropertyInner::Field(FieldData {
                        preferred_def_locs: _,
                        key_loc: _,
                        type_: t2,
                        polarity: p2,
                        optional: opt2,
                    }),
                ) => {
                    let merged_type =
                        type_util::union_of_ts(reason.dupe(), vec![t1.dupe(), t2.dupe()], None);
                    let merged_polarity = mapped_type_meet_polarity(*p1, *p2);
                    Some(Property::new(PropertyInner::Field(FieldData {
                        preferred_def_locs: pl1.dupe(),
                        key_loc: kl1.dupe(),
                        type_: merged_type,
                        polarity: merged_polarity,
                        optional: *opt1 || *opt2,
                    })))
                }
                _ => {
                    /* map_object only ever produces Field props (line below). Other prop kinds shouldn't appear. */
                    Some(existing_prop.dupe())
                }
            }
        }
    }
}

pub fn map_object<'cx>(
    filter_optional: &dyn Fn(&mut Context<'cx>, Type) -> Result<Type, FlowJsException>,
    name_remap: Option<&NameRemap>,
    poly_prop: &Type,
    mapped_type_flags: &MappedTypeFlags,
    strictness_kind: TypeStrictnessKind,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: &Reason,
    use_op: &UseOp,
    selected_keys: Option<&(Vec<(Name, Reason)>, Vec<Type>)>,
    slice: &object::Slice,
) -> Result<Type, FlowJsException> {
    let variance = mapped_type_flags.variance;
    let mapped_type_optionality = &mapped_type_flags.optional;
    let object::Slice {
        reason: _,
        strictness_kind: _,
        props,
        flags,
        frozen,
        generics,
        interface,
        literal: _,
        exact_object_type: _,
    } = slice;
    let mk_prop_type = |cx: &mut Context<'cx>,
                        key_t: Type,
                        prop_optional: bool|
     -> Result<(Type, bool), FlowJsException> {
        mk_mapped_prop_type(
            cx,
            filter_optional,
            use_op,
            mapped_type_optionality,
            poly_prop,
            key_t,
            prop_optional,
            strictness_kind,
        )
    };
    // A dictionary value has no optionality: an optional one may be `undefined`.
    let mk_dict_value_type =
        |cx: &mut Context<'cx>, key_t: Type| -> Result<Type, FlowJsException> {
            let (t, optional) = mk_prop_type(cx, key_t, false)?;
            Ok(type_util::slot_value_t(&t, optional))
        };
    /* Build the field for a given source key and its prop in the source object. */
    let build_source_field = |cx: &mut Context<'cx>,
                              key: &Name,
                              prop: &Property|
     -> Result<(ALoc, Property), FlowJsException> {
        let prop_t = property::type_(prop);
        let prop_polarity = match prop.deref() {
            PropertyInner::Method { writable: true, .. }
                if strictness_kind.is_typescript_loose() =>
            {
                Polarity::Neutral
            }
            _ => property::polarity(prop),
        };
        let key_loc = property::first_loc(prop)
            .unwrap_or_else(|| type_util::reason_of_t(prop_t).loc().dupe());
        // A symbol-typed key contributes its `unique symbol` type, not a string literal.
        let key_t = match key {
            Name::Symbol(_) => {
                let r = flow_common::reason::mk_reason(None, key_loc.dupe());
                flow_js_utils::type_of_key_name_with_env(env, key.dupe(), &r)
            }
            Name::Str(key_str) => {
                let key_str = key_str.dupe();
                Type::new(TypeInner::DefT(
                    flow_common::reason::mk_reason(None, key_loc.dupe()),
                    DefT::new(DefTInner::SingletonStrT {
                        from_annot: true,
                        value: key_str,
                    }),
                ))
            }
        };
        let prop_optional = property::is_optional(prop);
        let polarity = if *frozen {
            Polarity::Positive
        } else {
            mk_variance(variance, prop_polarity)
        };
        let (type_, optional) = mk_prop_type(cx, key_t, prop_optional)?;
        let field = Property::new(PropertyInner::Field(FieldData {
            preferred_def_locs: None,
            key_loc: Some(key_loc.dupe()),
            type_,
            polarity,
            optional,
        }));
        Ok((key_loc, field))
    };
    let any_field = || -> Property {
        Property::new(PropertyInner::Field(FieldData {
            preferred_def_locs: None,
            key_loc: None,
            type_: any_t::why(AnySource::AnyError(None), reason.dupe()),
            polarity: if *frozen {
                Polarity::Positive
            } else {
                Polarity::Neutral
            },
            optional: false,
        }))
    };
    let meet_polarity = mapped_type_meet_polarity;
    let (
        out_props,
        extra_indexer_keys,
        extra_indexer_value_ts,
        extra_indexer_polarity_opt,
        extra_indexer_entries,
    ): (
        BTreeMap<Name, Property>,
        Vec<Type>,
        Vec<Type>,
        Option<Polarity>,
        Vec<(Type, Type, Polarity)>,
    ) = match name_remap {
        None => {
            let keys: Vec<Name> = match selected_keys {
                Some((keys_with_reason, _)) => {
                    keys_with_reason.iter().map(|(k, _)| k.clone()).collect()
                }
                None => props.keys().duped().collect(),
            };
            let mut out: BTreeMap<Name, Property> = BTreeMap::new();
            for key in &keys {
                match props.get(key) {
                    None => {
                        out.insert(key.dupe(), any_field());
                    }
                    Some(prop) => {
                        let (_, field) = build_source_field(cx, key, prop)?;
                        out.insert(key.dupe(), field);
                    }
                }
            }
            (out, vec![], vec![], None, vec![])
        }
        Some(NameRemap {
            per_source,
            source_indexers: _,
            selected_xs_keys: _,
        }) => {
            let source_keys: Vec<Name> = match selected_keys {
                Some((keys_with_reason, _)) => {
                    keys_with_reason.iter().map(|(k, _)| k.clone()).collect()
                }
                None => props.keys().duped().collect(),
            };
            let mut out_map: BTreeMap<Name, Property> = BTreeMap::new();
            let mut idx_keys: Vec<Type> = Vec::new();
            let mut idx_values: Vec<Type> = Vec::new();
            let mut idx_polarity: Option<Polarity> = None;
            let mut idx_entries: Vec<(Type, Type, Polarity)> = Vec::new();
            for src_key in &source_keys {
                match per_source.get(src_key) {
                    None => {
                        /* Unreachable: [compute_name_remap] populates [per_source] for every source key
                         * iterated here. Drop silently if it ever happens. */
                    }
                    Some(PerSourceDispatch {
                        dest_names,
                        indexer_keys,
                    }) => match props.get(src_key) {
                        None => {
                            let f = any_field();
                            for (n, _r) in dest_names {
                                name_utils::map::update(
                                    n.dupe(),
                                    |e| merge_field(reason, e, &f),
                                    &mut out_map,
                                );
                            }
                        }
                        Some(prop) => {
                            let (_, field) = build_source_field(cx, src_key, prop)?;
                            for (n, _r) in dest_names {
                                name_utils::map::update(
                                    n.dupe(),
                                    |e| merge_field(reason, e, &field),
                                    &mut out_map,
                                );
                            }
                            let (value_ts_for_indexer, field_polarity) = match field.deref() {
                                PropertyInner::Field(FieldData {
                                    type_,
                                    polarity,
                                    optional,
                                    ..
                                }) => (
                                    vec![type_util::slot_value_t(type_, *optional)],
                                    Some(*polarity),
                                ),
                                _ => (vec![], None),
                            };
                            if !indexer_keys.is_empty() {
                                let pol = field_polarity.unwrap_or(Polarity::Neutral);
                                for k in indexer_keys {
                                    for v in &value_ts_for_indexer {
                                        idx_entries.push((k.dupe(), v.dupe(), pol));
                                    }
                                }
                                let mut new_idx_keys = indexer_keys.clone();
                                new_idx_keys.append(&mut idx_keys);
                                idx_keys = new_idx_keys;
                                let mut new_idx_values = value_ts_for_indexer;
                                new_idx_values.append(&mut idx_values);
                                idx_values = new_idx_values;
                                idx_polarity = match (idx_polarity, field_polarity) {
                                    (None, p) => p,
                                    (p, None) => p,
                                    (Some(a), Some(b)) => Some(meet_polarity(a, b)),
                                };
                            }
                        }
                    },
                }
            }
            (out_map, idx_keys, idx_values, idx_polarity, idx_entries)
        }
    };
    let props_map = out_props;
    let source_polarity = |cx: &mut Context<'cx>, key: &Type, dicts: &[DictType]| -> Polarity {
        let cov = most_specific_covering(cx, env, key, dicts);
        if let Some(p) = cov.iter().map(|d| d.dict_polarity).reduce(meet_polarity) {
            return p;
        }
        dicts
            .iter()
            .filter(|d| slice_keys_overlap(key, &d.key))
            .map(|d| d.dict_polarity)
            .reduce(meet_polarity)
            .unwrap_or(Polarity::Neutral)
    };
    let obj_kind = match name_remap {
        None => match (selected_keys, &flags.obj_kind) {
            (Some((_, indexers)), _) if indexers.is_empty() => ObjKind::Exact,
            (Some((_, xs)), ObjKind::Indexed(dicts)) => {
                if let [dict_t] = dicts.as_slice() {
                    let dict_key = type_util::union_of_ts(reason.dupe(), xs.clone(), None);
                    let dict_t_prime = DictType {
                        key: dict_key,
                        value: mk_dict_value_type(cx, dict_t.key.dupe())?,
                        dict_polarity: mk_variance(variance, dict_t.dict_polarity),
                        entry_loc: None,
                        ..dict_t.dupe()
                    };
                    ObjKind::indexed(dict_t_prime)
                } else {
                    let grouped_xs = group_mapped_type_indexer_keys(reason, xs);
                    let mut out = Vec::with_capacity(grouped_xs.len());
                    for x in &grouped_xs {
                        let src_pol = source_polarity(cx, x, dicts);
                        out.push(DictType {
                            dict_name: None,
                            key: x.dupe(),
                            value: mk_dict_value_type(cx, x.dupe())?,
                            dict_polarity: mk_variance(variance, src_pol),
                            entry_loc: None,
                        });
                    }
                    obj_type::obj_kind_from_dicts(out, ObjKind::Exact)
                }
            }
            (Some((_, xs)), _) => {
                let key = type_util::union_of_ts(reason.dupe(), xs.clone(), None);
                let dict = DictType {
                    dict_name: None,
                    key,
                    value: any_t::why(AnySource::AnyError(None), reason.dupe()),
                    dict_polarity: Polarity::Neutral,
                    entry_loc: None,
                };
                ObjKind::indexed(dict)
            }
            (None, ObjKind::Indexed(dicts)) => {
                let mut out = Vec::with_capacity(dicts.len());
                for dict_t in dicts.iter() {
                    out.push(DictType {
                        value: mk_dict_value_type(cx, dict_t.key.dupe())?,
                        dict_polarity: mk_variance(variance, dict_t.dict_polarity),
                        entry_loc: None,
                        ..dict_t.dupe()
                    });
                }
                obj_type::obj_kind_from_dicts(out, ObjKind::Exact)
            }
            (None, _) => flags.obj_kind.clone(),
        },
        Some(NameRemap {
            per_source,
            source_indexers,
            selected_xs_keys,
        }) => {
            let source_indexers_dropped = !source_indexers.is_empty()
                && source_indexers
                    .iter()
                    .all(|r| matches!(r, SourceIndexerRemap::DropSourceIndexer));
            let is_identity_remap = per_source.iter().all(|(src_key, dispatch)| {
                /* True when every source key remaps to exactly itself with no indexer keys.
                 * Non-identity remaps cannot inherit the source's open shape: the result's
                 * only known properties are the explicitly-named destinations. */
                let PerSourceDispatch {
                    dest_names,
                    indexer_keys,
                } = dispatch;
                match (dest_names.as_slice(), indexer_keys.as_slice()) {
                    ([(dst_name, _)], []) => src_key == dst_name,
                    _ => false,
                }
            });
            if let ObjKind::Indexed(dicts) = &flags.obj_kind {
                let mut out: Vec<(DictType, bool)> = Vec::new();
                // Merge destination indexers that remap to equivalent keys by unioning values
                // and meeting polarity, rather than emitting duplicate same-key dicts.
                let push_or_merge_dict =
                    |cx: &mut Context<'cx>,
                     out: &mut Vec<(DictType, bool)>,
                     new_dict: DictType,
                     non_identity: bool| {
                        for (existing, existing_non_identity) in out.iter_mut() {
                            if slice_keys_equiv(cx, env, &existing.key, &new_dict.key)
                                || (slice_key_sub(&existing.key, &new_dict.key)
                                    && slice_key_sub(&new_dict.key, &existing.key))
                            {
                                existing.value = type_util::union_of_ts(
                                    reason.dupe(),
                                    vec![existing.value.dupe(), new_dict.value],
                                    None,
                                );
                                existing.dict_polarity =
                                    meet_polarity(existing.dict_polarity, new_dict.dict_polarity);
                                *existing_non_identity |= non_identity;
                                return;
                            }
                        }
                        out.push((new_dict, non_identity));
                    };
                for (remap, dict_t) in source_indexers.iter().zip(dicts.iter()) {
                    if let SourceIndexerRemap::KeepSourceIndexerKey(new_key) = remap {
                        let value = mk_dict_value_type(cx, dict_t.key.dupe())?;
                        let non_identity = !slice_keys_equiv(cx, env, &dict_t.key, new_key);
                        push_or_merge_dict(
                            cx,
                            &mut out,
                            DictType {
                                dict_name: None,
                                key: new_key.dupe(),
                                value,
                                dict_polarity: mk_variance(variance, dict_t.dict_polarity),
                                entry_loc: None,
                            },
                            non_identity,
                        );
                    }
                }
                for (orig_x, new_key) in selected_xs_keys {
                    let (val_key, src_pol) = if let [dict_t] = dicts.as_slice() {
                        let vk = if crate::flow_js::FlowJs::speculative_subtyping_succeeds_with_flow_errors(
                            cx,
                            env,
                            orig_x,
                            &dict_t.key,
                        )? {
                            orig_x.dupe()
                        } else {
                            dict_t.key.dupe()
                        };
                        (vk, dict_t.dict_polarity)
                    } else {
                        (orig_x.dupe(), source_polarity(cx, orig_x, dicts))
                    };
                    let value = mk_dict_value_type(cx, val_key)?;
                    let non_identity =
                        dicts.len() == 1 || !slice_keys_equiv(cx, env, orig_x, new_key);
                    push_or_merge_dict(
                        cx,
                        &mut out,
                        DictType {
                            dict_name: None,
                            key: new_key.dupe(),
                            value,
                            dict_polarity: mk_variance(variance, src_pol),
                            entry_loc: None,
                        },
                        non_identity,
                    );
                }
                for (key, value, dict_polarity) in extra_indexer_entries {
                    push_or_merge_dict(
                        cx,
                        &mut out,
                        DictType {
                            dict_name: None,
                            key,
                            value,
                            dict_polarity,
                            entry_loc: None,
                        },
                        true,
                    );
                }
                // Merge incomparable overlapping destination dicts (e.g. `` `foo_${string}` ``
                // and `` `${string}_bar` ``, or `number` and `` `1${string}` ``, or unreduced
                // duplicate `TemplateLiteralT`/`StringMappingT` keys) so shared keys read the
                // union of their remapped values rather than intersecting them.
                let mut merged: Vec<(DictType, bool)> = Vec::with_capacity(out.len());
                for (d, ni) in out {
                    let mut cur = d;
                    let mut cur_ni = ni;
                    let mut i = 0;
                    while i < merged.len() {
                        let (ref m, m_ni) = merged[i];
                        let incomparable_overlap = (cur_ni || m_ni || selected_keys.is_some())
                            && slice_keys_overlap(&cur.key, &m.key)
                            && !slice_key_sub(&cur.key, &m.key)
                            && !slice_key_sub(&m.key, &cur.key);
                        if incomparable_overlap {
                            let (prev, prev_ni) = merged.remove(i);
                            let key = if slice_keys_equiv(cx, env, &prev.key, &cur.key) {
                                prev.key
                            } else {
                                type_util::union_of_ts(reason.dupe(), vec![prev.key, cur.key], None)
                            };
                            cur = DictType {
                                dict_name: None,
                                key,
                                value: type_util::union_of_ts(
                                    reason.dupe(),
                                    vec![prev.value, cur.value],
                                    None,
                                ),
                                dict_polarity: meet_polarity(prev.dict_polarity, cur.dict_polarity),
                                entry_loc: None,
                            };
                            cur_ni |= prev_ni;
                            i = 0;
                        } else {
                            i += 1;
                        }
                    }
                    merged.push((cur, cur_ni));
                }
                let mut out = merged;
                // Propagate values both ways between strictly nested remapped dicts
                // (`di.key <: dj.key`) when at least one side was non-identity remapped,
                // so neither a narrower nor a broader read can observe a missing union arm.
                let orig_vals: Vec<(Type, Type, Polarity, bool)> = out
                    .iter()
                    .map(|(d, ni)| (d.key.dupe(), d.value.dupe(), d.dict_polarity, *ni))
                    .collect();
                for (i, (di, ni_i)) in out.iter_mut().enumerate() {
                    for (j, (kj, vj, pj, ni_j)) in orig_vals.iter().enumerate() {
                        if i != j
                            && (*ni_i || *ni_j)
                            && ((slice_key_sub(&di.key, kj) && !slice_key_sub(kj, &di.key))
                                || (slice_key_sub(kj, &di.key) && !slice_key_sub(&di.key, kj)))
                        {
                            di.value = type_util::union_of_ts(
                                reason.dupe(),
                                vec![di.value.dupe(), vj.dupe()],
                                None,
                            );
                            di.dict_polarity = meet_polarity(di.dict_polarity, *pj);
                        }
                    }
                }
                let out_dicts: Vec<DictType> = out.into_iter().map(|(d, _)| d).collect();
                if out_dicts.is_empty() {
                    match selected_keys {
                        Some(_) => ObjKind::Exact,
                        None if source_indexers_dropped => ObjKind::Exact,
                        None if is_identity_remap => flags.obj_kind.clone(),
                        None => ObjKind::Exact,
                    }
                } else {
                    obj_type::obj_kind_from_dicts(out_dicts, ObjKind::Exact)
                }
            } else {
                let (dict_idx_keys, dict_value_opt, dict_polarity_opt): (
                    Vec<Type>,
                    Option<Type>,
                    Option<Polarity>,
                ) = if !selected_xs_keys.is_empty() {
                    (
                        selected_xs_keys.iter().map(|(_, k)| k.dupe()).collect(),
                        Some(any_t::why(AnySource::AnyError(None), reason.dupe())),
                        Some(Polarity::Neutral),
                    )
                } else {
                    (vec![], None, None)
                };
                let mut all_idx_keys = extra_indexer_keys.clone();
                all_idx_keys.extend(dict_idx_keys.iter().duped());
                let combined_polarity = match (extra_indexer_polarity_opt, dict_polarity_opt) {
                    (None, None) => Polarity::Neutral,
                    (Some(p), None) | (None, Some(p)) => p,
                    (Some(a), Some(b)) => meet_polarity(a, b),
                };
                let combined_value = || -> Type {
                    match (&extra_indexer_value_ts, &dict_value_opt) {
                        (vs, Some(v)) if vs.is_empty() => v.dupe(),
                        (vs, None) => type_util::union_of_ts(reason.dupe(), vs.clone(), None),
                        (vs, Some(v)) => {
                            let mut all = vec![v.dupe()];
                            all.extend(vs.iter().duped());
                            type_util::union_of_ts(reason.dupe(), all, None)
                        }
                    }
                };
                match all_idx_keys.as_slice() {
                    [] => {
                        /* No destination indexer contributions. We default to Exact when selected_keys is Some
                         * (matching the legacy arm for `Some` with no indexers) or when name_type explicitly dropped the
                         * source dict (`as empty` on the dict key). For homomorphic remaps without a destination
                         * indexer, preserve flags.obj_kind only when the remap is identity (every source key maps
                         * to itself); a non-identity remap produces a closed shape because the result's only
                         * known properties are the explicitly-named destinations. */
                        match selected_keys {
                            Some(_) => ObjKind::Exact,
                            None if source_indexers_dropped => ObjKind::Exact,
                            None if is_identity_remap => flags.obj_kind.clone(),
                            None => ObjKind::Exact,
                        }
                    }
                    [k] => ObjKind::indexed(DictType {
                        dict_name: None,
                        key: k.dupe(),
                        value: combined_value(),
                        dict_polarity: combined_polarity,
                        entry_loc: None,
                    }),
                    _ => {
                        let key = type_util::union_of_ts(reason.dupe(), all_idx_keys.clone(), None);
                        ObjKind::indexed(DictType {
                            dict_name: None,
                            key,
                            value: combined_value(),
                            dict_polarity: combined_polarity,
                            entry_loc: None,
                        })
                    }
                }
            }
        }
    };
    let call = None;
    let id = cx.generate_property_map(props_map.into());
    let proto = Type::new(TypeInner::ObjProtoT(reason.dupe()));
    let flags = Flags {
        obj_kind,
        ..flags.clone()
    };
    Ok(mk_object_type(
        cx,
        reason,
        false,
        true,
        interface.clone(),
        flow_common::subst_name::OpKind::MappedObject,
        &flags,
        call,
        id,
        proto,
        generics.clone(),
        strictness_kind,
        ObjLiteral::NonLiteral,
    ))
}

pub fn run<'cx, A>(
    add_output: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        ErrorMessage<ALoc>,
    ) -> Result<(), FlowJsException>,
    return_: &dyn Fn(&mut Context<'cx>, UseOp, Type) -> Result<A, FlowJsException>,
    next: &dyn Fn(
        &mut Context<'cx>,
        UseOp,
        &object::Tool,
        &Reason,
        Vec1<object::Slice>,
    ) -> Result<A, FlowJsException>,
    recurse: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        UseOp,
        &Reason,
        object::ResolveTool,
        &object::Tool,
        Type,
    ) -> Result<A, FlowJsException>,
    join_outputs: &dyn Fn(&mut Context<'cx>, &Reason, Vec<A>) -> A,
    statics: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        &Reason,
        &Type,
    ) -> Result<Type, FlowJsException>,
    cx: &mut Context<'cx>,
    use_op: UseOp,
    reason: &Reason,
    resolve_tool: object::ResolveTool,
    tool: &object::Tool,
    l: &Type,
) -> Result<A, FlowJsException> {
    run_with_env::<A>(
        add_output,
        return_,
        next,
        recurse,
        join_outputs,
        statics,
        cx,
        &FlowJsEnv::entry(),
        use_op,
        reason,
        resolve_tool,
        tool,
        l,
    )
}

pub fn run_with_env<'cx, A>(
    add_output: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        ErrorMessage<ALoc>,
    ) -> Result<(), FlowJsException>,
    return_: &dyn Fn(&mut Context<'cx>, UseOp, Type) -> Result<A, FlowJsException>,
    next: &dyn Fn(
        &mut Context<'cx>,
        UseOp,
        &object::Tool,
        &Reason,
        Vec1<object::Slice>,
    ) -> Result<A, FlowJsException>,
    recurse: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        UseOp,
        &Reason,
        object::ResolveTool,
        &object::Tool,
        Type,
    ) -> Result<A, FlowJsException>,
    join_outputs: &dyn Fn(&mut Context<'cx>, &Reason, Vec<A>) -> A,
    statics: &dyn Fn(
        &mut Context<'cx>,
        &FlowJsEnv,
        &Reason,
        &Type,
    ) -> Result<Type, FlowJsException>,
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: UseOp,
    reason: &Reason,
    resolve_tool: object::ResolveTool,
    tool: &object::Tool,
    l: &Type,
) -> Result<A, FlowJsException> {
    match resolve_tool {
        object::ResolveTool::Resolve(rt) => resolve_with_env(
            add_output,
            return_,
            next,
            recurse,
            join_outputs,
            statics,
            cx,
            env,
            use_op,
            reason,
            rt,
            tool,
            l,
        ),
        object::ResolveTool::Super(acc, pending, rt) => super_(
            return_,
            next,
            recurse,
            statics,
            cx,
            env,
            use_op,
            reason,
            (*rt).clone(),
            tool,
            acc,
            pending,
            l,
        ),
    }
}
