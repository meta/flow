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
use flow_aloc::ALocId;
use flow_common::polarity::Polarity;
use flow_common::reason::Name;
use flow_common::reason::Reason;
use flow_common::reason::mk_reason;
use flow_common::subst_name::OpKind;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_typing_context::Context;
use flow_typing_errors::error_message::EInvalidExactObjectIntersectionData;
use flow_typing_flow_common::concrete_type_eq;
use flow_typing_flow_common::flow_js_utils;
use flow_typing_flow_common::flow_js_utils::FlowJsException;
use flow_typing_flow_common::obj_type;
use flow_typing_generics::spread_empty;
use flow_typing_type::type_::DefT;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::Flags;
use flow_typing_type::type_::InstType;
use flow_typing_type::type_::InstTypeInner;
use flow_typing_type::type_::InstanceKind;
use flow_typing_type::type_::InstanceT;
use flow_typing_type::type_::InstanceTInner;
use flow_typing_type::type_::Literal;
use flow_typing_type::type_::ObjKind;
use flow_typing_type::type_::ObjLiteral;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::Property;
use flow_typing_type::type_::PropertyInner;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::inter_rep;
use flow_typing_type::type_::object;
use flow_typing_type::type_::properties;
use flow_typing_type::type_::property;
use flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT;
use flow_typing_type::type_util;
use flow_typing_type::type_util::reason_of_t;
use flow_typing_type::type_util::ref_loc_of_t;

use super::Normalization;
use super::Normalizer;
use super::make_recursive_eval;
use crate::flow_js::FlowJs;
use crate::slice_utils;
use crate::slice_utils::SliceIntersection;

/// `Some(is_exact)` for a member that can be merged. Callable and constructible
/// members are not: an intersection of signatures is an overload, which a
/// spread-style merge would drop. Instantiated generic interfaces are left
/// alone, so they keep their type arguments. So is TypeScript's `object`, an
/// interface that rejects primitives: the merge would accept them.
fn supported_object(t: &Type) -> Option<bool> {
    match t.deref() {
        TypeInner::DefT(_, def_t) => match def_t.deref() {
            DefTInner::ObjT(obj) if obj.call_t.is_none() => Some(
                matches!(obj.flags.obj_kind, ObjKind::Exact)
                    && !obj.strictness_kind.is_typescript_loose(),
            ),
            DefTInner::InstanceT(instance)
                if matches!(
                    instance.inst.inst_kind,
                    InstanceKind::InterfaceKind {
                        reject_primitives: false,
                        ..
                    }
                ) && instance.inst.type_args.is_empty()
                    && instance.inst.inst_call_t.is_none()
                    && instance.inst.inst_construct_t.is_none() =>
            {
                Some(false)
            }
            _ => None,
        },
        _ => None,
    }
}

/// Own props shadow proto props, as in property lookup on an instance.
fn interface_props<'cx>(cx: &mut Context<'cx>, instance: &InstType) -> properties::Id {
    let own = cx.find_props(instance.own_props.dupe());
    let proto = cx.find_props(instance.proto_props.dupe());
    if proto.is_empty() {
        return cx.generate_property_map(own);
    }
    let mut map: BTreeMap<Name, Property> = own.iter().map(|(k, v)| (k.dupe(), v.dupe())).collect();
    for (name, prop) in proto.iter() {
        map.entry(name.dupe()).or_insert_with(|| prop.dupe());
    }
    cx.generate_property_map(properties::PropertiesMap::from_btree_map(map))
}

/// The merge combines the polarities of a shared prop with `Polarity::mult`,
/// which only agrees with intersection for read-only and neutral props: two
/// write-only props would multiply into a read-only one. It also keeps one type
/// per prop, so a getter/setter pair would lose its setter type.
fn supported_props(props: &properties::PropertiesMap) -> bool {
    props.iter().all(|(_, prop)| {
        property::polarity(prop) != Polarity::Negative
            && !matches!(prop.deref(), PropertyInner::GetSet(_))
    })
}

/// Turns members into the object slices that get merged. An interface
/// contributes a slice for itself and for each of its supers, so inherited
/// props take part in the merge; `seen_interfaces` visits each interface once,
/// which stops cyclic `extends` and skips repeated diamond ancestors.
struct Collector<F> {
    concretize: F,
    seen_interfaces: BTreeSet<(ALocId, properties::Id)>,
}

impl<F> Collector<F> {
    /// `allow_proto` accepts the `ObjProtoT`/`NullProtoT` that ends a chain of
    /// interface supers; it adds no props.
    fn collect<'cx, E>(
        &mut self,
        cx: &mut Context<'cx>,
        t: &Type,
        allow_proto: bool,
    ) -> Result<Option<Vec<object::Slice>>, E>
    where
        F: FnMut(&mut Context<'cx>, &Reason, &Type) -> Result<Vec<Type>, E>,
    {
        match t.deref() {
            TypeInner::DefT(r, def_t) => match def_t.deref() {
                DefTInner::ObjT(obj) if obj.call_t.is_none() => {
                    if !supported_props(&cx.find_props(obj.props_tmap.dupe())) {
                        return Ok(None);
                    }
                    Ok(Some(vec![slice_utils::object_slice(
                        cx,
                        None,
                        r,
                        obj.props_tmap.dupe(),
                        &obj.flags,
                        None,
                        false,
                        spread_empty(),
                        obj.strictness_kind,
                        ObjLiteral::NonLiteral,
                    )]))
                }
                DefTInner::InstanceT(instance) if supported_object(t).is_some() => {
                    if !self.seen_interfaces.insert((
                        instance.inst.class_id.dupe(),
                        instance.inst.own_props.dupe(),
                    )) {
                        return Ok(Some(Vec::new()));
                    }
                    let props = interface_props(cx, &instance.inst);
                    if !supported_props(&cx.find_props(props.dupe())) {
                        return Ok(None);
                    }
                    let mut slices = vec![slice_utils::interface_slice(
                        cx,
                        r,
                        &instance.static_,
                        instance.inst.clone(),
                        props,
                        false,
                        None,
                        spread_empty(),
                    )];
                    let concrete_supers =
                        (self.concretize)(cx, reason_of_t(&instance.super_), &instance.super_)?;
                    if concrete_supers.is_empty() {
                        return Ok(None);
                    }
                    for super_t in flatten(concrete_supers) {
                        let Some(mut super_slices) = self.collect(cx, &super_t, true)? else {
                            return Ok(None);
                        };
                        slices.append(&mut super_slices);
                    }
                    Ok(Some(slices))
                }
                _ => Ok(None),
            },
            TypeInner::IntersectionT(_, rep) => {
                let mut slices = Vec::new();
                for member in rep.members_iter() {
                    let concrete = (self.concretize)(cx, reason_of_t(member), member)?;
                    let [concrete] = concrete.as_slice() else {
                        return Ok(None);
                    };
                    let Some(mut member_slices) = self.collect(cx, concrete, allow_proto)? else {
                        return Ok(None);
                    };
                    slices.append(&mut member_slices);
                }
                Ok(Some(slices))
            }
            TypeInner::ObjProtoT(_) | TypeInner::NullProtoT(_) if allow_proto => {
                Ok(Some(Vec::new()))
            }
            _ => Ok(None),
        }
    }
}

fn flatten(members: Vec<Type>) -> Vec<Type> {
    let mut todo: VecDeque<Type> = members.into();
    let mut result = Vec::new();
    while let Some(t) = todo.pop_front() {
        match t.deref() {
            TypeInner::IntersectionT(_, rep) => {
                let nested: Vec<Type> = rep.members_iter().duped().collect();
                for member in nested.into_iter().rev() {
                    todo.push_front(member);
                }
            }
            _ => result.push(t),
        }
    }
    result
}

/// The merge reads a member's indexer for every named prop the other members
/// have, whatever its key, so a `number`-keyed indexer would wrongly intersect
/// a named prop with its value type; only a `string` key covers every name. One
/// merged indexer cannot describe two key types, so all keys must agree.
/// Write-only indexers are rejected for the same reason as write-only props.
fn supported_dicts<'cx>(
    cx: &mut Context<'cx>,
    normalizer: &Normalizer<'_>,
    slices: &[object::Slice],
) -> bool {
    if slices
        .iter()
        .any(|slice| obj_type::get_dicts(&slice.flags.obj_kind).len() > 1)
    {
        return false;
    }
    let mut dicts = slices
        .iter()
        .filter_map(|slice| obj_type::get_dicts(&slice.flags.obj_kind).first());
    let has_named_props = slices.iter().any(|slice| !slice.props.is_empty());
    let has_symbol_props = slices
        .iter()
        .any(|slice| slice.props.keys().any(|k| matches!(k, Name::Symbol(_))));
    if dicts.clone().any(|dict| {
        dict.dict_polarity == Polarity::Negative
            || has_symbol_props
            || (has_named_props
                && !matches!(
                    dict.key.deref(),
                    TypeInner::DefT(_, def_t)
                        if matches!(def_t.deref(), DefTInner::StrGeneralT(Literal::AnyLiteral))
                ))
    }) {
        return false;
    }
    let Some(first) = dicts.next() else {
        return true;
    };
    dicts.all(|dict| concrete_type_eq::eq_with_env(cx, normalizer.env, &first.key, &dict.key))
}

/// Unlike object kit, whose result is a fresh writable copy, normalization
/// keeps indexer polarity and normalizes the intersection of shared types.
impl SliceIntersection for Normalizer<'_> {
    fn env(&self) -> &flow_typing_flow_js_env::FlowJsEnv {
        self.env
    }

    fn intersect(&self, cx: &mut Context<'_>, left: Type, right: Type) -> Type {
        if concrete_type_eq::eq_with_env(cx, self.env, &left, &right) {
            left
        } else {
            make_recursive_eval(cx, self.reason, left, right)
        }
    }

    fn dict_polarity(&self, polarity: Polarity) -> Polarity {
        polarity
    }

    /// The member that declares the prop optional also holds `undefined` there.
    fn optional_prop_type(&self, t: Type) -> Type {
        type_util::slot_value_t(&t, true)
    }

    fn indexer_types_other_props(&self) -> bool {
        true
    }
}

/// Exact objects forbid the properties they do not declare, so a required
/// property that an exact member lacks makes the intersection impossible.
/// Optional properties may be absent, so they are allowed.
fn invalid_exact_prop(
    normalizer: &Normalizer<'_>,
    exact_objects: &[(&Type, properties::PropertiesMap)],
    slices: &[object::Slice],
) -> Option<Box<EInvalidExactObjectIntersectionData<ALoc>>> {
    let forbidding = |name: &Name| {
        exact_objects
            .iter()
            .find(|(_, props)| !props.contains_key(name))
            .map(|(exact_object, _)| *exact_object)
    };
    slices
        .iter()
        .flat_map(|slice| slice.props.iter())
        .filter(|(_, prop)| !property::is_optional(prop))
        .find_map(|(name, _)| {
            let exact_object = forbidding(name)?;
            Some(Box::new(EInvalidExactObjectIntersectionData {
                loc: normalizer.reason.loc().dupe(),
                prop: name.dupe(),
                exact_object_loc: ref_loc_of_t(exact_object).dupe(),
                exact_object_desc: TypeOrTypeDescT::Type(exact_object.dupe()),
            }))
        })
}

/// Members merge like spreads, except that shared properties are intersected.
///
/// As with spreads, the result is exact if any member is, so
/// `{|a: A|} & {|b: B|}` is `{|a: A, b: B|}`. It is an inline interface when
/// every slice comes from an interface, and an object otherwise.
pub(super) fn normalize<'cx, E>(
    cx: &mut Context<'cx>,
    normalizer: &Normalizer<'_>,
    members: &[Type],
    concretize: impl FnMut(&mut Context<'cx>, &Reason, &Type) -> Result<Vec<Type>, E>,
) -> Result<Normalization, E> {
    let Some(exactness) = members
        .iter()
        .map(supported_object)
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(Normalization::Unchanged);
    };
    let mut collector = Collector {
        concretize,
        seen_interfaces: BTreeSet::new(),
    };
    let mut slices = Vec::new();
    let mut exact_objects = Vec::new();
    for (member, is_flow_exact) in members.iter().zip(exactness) {
        let Some(member_slices) = collector.collect(cx, member, false)? else {
            return Ok(Normalization::Unchanged);
        };
        if is_flow_exact {
            exact_objects.extend(
                member_slices
                    .iter()
                    .map(|slice| (member, slice.props.dupe())),
            );
        }
        slices.extend(member_slices);
    }
    if !supported_dicts(cx, normalizer, &slices) {
        return Ok(Normalization::Unchanged);
    }
    // A TypeScript member would make the merged object loose, dropping the
    // exactness checks of the exact members.
    if !exact_objects.is_empty()
        && slices
            .iter()
            .any(|slice| slice.strictness_kind.is_typescript_loose())
    {
        return Ok(Normalization::Unchanged);
    }
    let invalid_exact = invalid_exact_prop(normalizer, &exact_objects, &slices);
    let interface = slices.first().and_then(|first| {
        slices
            .iter()
            .all(|slice| slice.interface.is_some())
            .then(|| first.interface.clone())
            .flatten()
    });
    let mut slices = slices.into_iter();
    let Some(first) = slices.next() else {
        return Ok(Normalization::Unchanged);
    };
    let slice_reason = mk_reason(None, normalizer.reason.loc().dupe());
    let mut merged = slices.fold(first, |merged, slice| {
        slice_utils::intersect_slices(cx, normalizer, &slice_reason, &merged, &slice)
    });
    merged.interface = interface;
    let id = cx.generate_property_map(merged.props);
    let proto = Type::new(TypeInner::ObjProtoT(normalizer.reason.dupe()));
    let t = slice_utils::mk_object_type(
        cx,
        &merged.reason,
        false,
        true,
        merged.interface,
        OpKind::CreateElement,
        &merged.flags,
        None,
        id,
        proto,
        merged.generics,
        merged.strictness_kind,
        ObjLiteral::NonLiteral,
    );
    Ok(match invalid_exact {
        Some(invalid) => Normalization::InvalidExact(t, invalid),
        None => Normalization::Normalized(t),
    })
}

/// Apparent-type merge policy matching TypeScript's `createUnionOrIntersectionProperty`
/// (`checker.go:21357`) and `appendIndexInfo` (`checker.go:21251`): shared named properties
/// are intersected with each other without letting indexers type unrelated named properties,
/// and index signatures of distinct key types remain additive while matching keys intersect.
struct ApparentPolicy<'a>(&'a Normalizer<'a>);

impl SliceIntersection for ApparentPolicy<'_> {
    fn env(&self) -> &flow_typing_flow_js_env::FlowJsEnv {
        self.0.env
    }

    fn intersect(&self, cx: &mut Context<'_>, left: Type, right: Type) -> Type {
        if concrete_type_eq::eq_with_env(cx, self.0.env, &left, &right) {
            left
        } else {
            make_recursive_eval(cx, self.0.reason, left, right)
        }
    }

    fn dict_polarity(&self, polarity: Polarity) -> Polarity {
        polarity
    }

    fn optional_prop_type(&self, t: Type) -> Type {
        type_util::slot_value_t(&t, true)
    }

    fn indexer_types_other_props(&self) -> bool {
        false
    }
}

type InstanceKey = (
    ALocId,
    properties::Id,
    properties::Id,
    Option<i32>,
    Option<i32>,
    Vec<Type>,
    Vec<flow_typing_type::type_::DictType>,
);

/// Collects structural slices, call signatures, and construct signatures from apparent
/// intersection members (objects, interfaces, classes, functions, and class constructors).
struct ApparentCollector<'a> {
    env: &'a flow_typing_flow_js_env::FlowJsEnv,
    trace: Option<DepthTrace>,
    target_class_id: Option<&'a ALocId>,
    allow_class_members: bool,
    seen_instances: BTreeSet<InstanceKey>,
    slices: Vec<object::Slice>,
    call_ts: Vec<Type>,
    construct_ts: Vec<Type>,
    has_abstract_construct: bool,
    has_flow_exact: bool,
    has_inexact: bool,
    all_from_instances: bool,
    has_flow_member: bool,
    strictness_kind: TypeStrictnessKind,
}

impl<'a> ApparentCollector<'a> {
    fn implements_target_class_id<'cx>(
        &self,
        cx: &mut Context<'cx>,
        target_id: &ALocId,
        implements: &[Type],
    ) -> Result<bool, FlowJsException> {
        let mut stack: Vec<Type> = implements.iter().duped().collect();
        let mut seen: BTreeSet<Type> = BTreeSet::new();
        while let Some(cur) = stack.pop() {
            if !seen.insert(cur.dupe()) {
                continue;
            }
            for concrete in FlowJs::possible_concrete_types_for_inspection_with_env(
                cx,
                self.env,
                self.trace,
                reason_of_t(&cur),
                &cur,
            )? {
                match concrete.deref() {
                    TypeInner::IntersectionT(_, rep) => {
                        stack.extend(rep.members_iter().duped());
                    }
                    TypeInner::DefT(_, deref!(DefTInner::InstanceT(inst))) => {
                        if &inst.inst.class_id == target_id && !inst.inst.type_args.is_empty() {
                            return Ok(true);
                        }
                        stack.push(inst.super_.dupe());
                        stack.extend(inst.implements.iter().duped());
                    }
                    _ => {}
                }
            }
        }
        Ok(false)
    }

    fn collect_class_statics<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        this: &Type,
    ) -> Result<bool, FlowJsException> {
        let trace = self.trace;
        let concretize = |cx: &mut Context<'_>, ty: &Type| {
            FlowJs::possible_concrete_types_for_inspection_with_env(
                cx,
                self.env,
                trace,
                reason_of_t(ty),
                ty,
            )
        };
        for inst_t in concretize(cx, this)? {
            let inst_pair = match inst_t.deref() {
                TypeInner::DefT(_, deref!(DefTInner::InstanceT(inst))) => {
                    Some((inst.inst.strictness_kind, inst.static_.dupe()))
                }
                TypeInner::ThisInstanceT(data) => Some((
                    data.instance.inst.strictness_kind,
                    data.instance.static_.dupe(),
                )),
                _ => None,
            };
            if let Some((strictness, static_)) = inst_pair {
                if !strictness.is_typescript_loose() {
                    self.has_flow_member = true;
                }
                self.strictness_kind = self.strictness_kind.join(strictness);
                for s in concretize(cx, &static_)? {
                    if !self.collect(cx, &s, true)? {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    fn collect<'cx>(
        &mut self,
        cx: &mut Context<'cx>,
        t: &Type,
        allow_proto: bool,
    ) -> Result<bool, FlowJsException> {
        match t.deref() {
            TypeInner::DefT(r, def_t) => match def_t.deref() {
                DefTInner::ObjT(obj) => {
                    let props = cx.find_props(obj.props_tmap.dupe());
                    if !supported_props(&props)
                        || obj_type::get_dicts(&obj.flags.obj_kind)
                            .iter()
                            .any(|d| d.dict_polarity == Polarity::Negative)
                    {
                        return Ok(false);
                    }
                    self.all_from_instances = false;
                    if let Some(call_id) = obj.call_t {
                        self.call_ts.push(cx.find_call(call_id));
                    }
                    if !obj.strictness_kind.is_typescript_loose() {
                        self.has_flow_member = true;
                    }
                    if matches!(obj.flags.obj_kind, ObjKind::Exact)
                        && !obj.strictness_kind.is_typescript_loose()
                    {
                        self.has_flow_exact = true;
                    } else if matches!(obj.flags.obj_kind, ObjKind::Inexact) {
                        self.has_inexact = true;
                    }
                    self.strictness_kind = self.strictness_kind.join(obj.strictness_kind);
                    self.slices.push(slice_utils::object_slice(
                        cx,
                        None,
                        r,
                        obj.props_tmap.dupe(),
                        &obj.flags,
                        None,
                        false,
                        spread_empty(),
                        obj.strictness_kind,
                        ObjLiteral::NonLiteral,
                    ));
                    Ok(true)
                }
                DefTInner::InstanceT(instance) => {
                    let is_class = matches!(instance.inst.inst_kind, InstanceKind::ClassKind);
                    let is_interface =
                        matches!(instance.inst.inst_kind, InstanceKind::InterfaceKind { .. });
                    if !is_interface && !(is_class && self.allow_class_members) {
                        return Ok(false);
                    }
                    if let Some(target_id) = self.target_class_id
                        && ((&instance.inst.class_id == target_id
                            && !instance.inst.type_args.is_empty())
                            || self.implements_target_class_id(
                                cx,
                                target_id,
                                &instance.implements,
                            )?)
                    {
                        return Ok(false);
                    }
                    if instance
                        .inst
                        .inst_dicts
                        .iter()
                        .any(|d| d.dict_polarity == Polarity::Negative)
                    {
                        return Ok(false);
                    }
                    let key: InstanceKey = (
                        instance.inst.class_id.dupe(),
                        instance.inst.own_props.dupe(),
                        instance.inst.proto_props.dupe(),
                        instance.inst.inst_call_t,
                        instance.inst.inst_construct_t,
                        instance
                            .inst
                            .type_args
                            .iter()
                            .map(|(_, _, t, _)| t.dupe())
                            .collect(),
                        instance.inst.inst_dicts.iter().duped().collect(),
                    );
                    if !self.seen_instances.insert(key) {
                        return Ok(true);
                    }
                    self.has_inexact = true;
                    if !instance.inst.strictness_kind.is_typescript_loose() {
                        self.has_flow_member = true;
                    }
                    self.strictness_kind = self.strictness_kind.join(instance.inst.strictness_kind);
                    let props_id = if is_class {
                        let own = cx.find_props(instance.inst.own_props.dupe());
                        let proto = cx.find_props(instance.inst.proto_props.dupe());
                        let mut map: BTreeMap<Name, Property> = own
                            .iter()
                            .filter(|(k, _)| k.as_str_opt() != Some("constructor"))
                            .map(|(k, v)| (k.dupe(), v.dupe()))
                            .collect();
                        for (k, v) in proto.iter() {
                            if k.as_str_opt() != Some("constructor") {
                                map.entry(k.dupe()).or_insert_with(|| v.dupe());
                            }
                        }
                        cx.generate_property_map(properties::PropertiesMap::from_btree_map(map))
                    } else {
                        interface_props(cx, &instance.inst)
                    };
                    if !supported_props(&cx.find_props(props_id.dupe())) {
                        return Ok(false);
                    }
                    if let Some(call_id) = instance.inst.inst_call_t {
                        self.call_ts.push(cx.find_call(call_id));
                    }
                    if let Some(construct_id) = instance.inst.inst_construct_t {
                        if instance.inst.inst_abstract {
                            self.has_abstract_construct = true;
                        }
                        self.construct_ts
                            .push(flow_js_utils::read_construct_t(cx, construct_id));
                    }
                    self.slices.push(slice_utils::interface_slice(
                        cx,
                        r,
                        &instance.static_,
                        instance.inst.clone(),
                        props_id,
                        false,
                        None,
                        spread_empty(),
                    ));
                    let concrete_supers = FlowJs::possible_concrete_types_for_inspection_with_env(
                        cx,
                        self.env,
                        self.trace,
                        reason_of_t(&instance.super_),
                        &instance.super_,
                    )?;
                    for super_t in flatten(concrete_supers) {
                        if !self.collect(cx, &super_t, true)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                DefTInner::FunT(statics, ft) => {
                    self.all_from_instances = false;
                    if !ft.strictness_kind.is_typescript_loose() {
                        self.has_flow_member = true;
                    }
                    self.strictness_kind = self.strictness_kind.join(ft.strictness_kind);
                    self.call_ts.push(t.dupe());
                    let concrete_statics = FlowJs::possible_concrete_types_for_inspection_with_env(
                        cx,
                        self.env,
                        self.trace,
                        reason_of_t(statics),
                        statics,
                    )?;
                    for s in flatten(concrete_statics) {
                        if !self.collect(cx, &s, true)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                DefTInner::ClassT(this) => {
                    let concretize = |cx: &mut Context<'_>, ty: &Type| {
                        FlowJs::possible_concrete_types_for_inspection_with_env(
                            cx,
                            self.env,
                            self.trace,
                            reason_of_t(ty),
                            ty,
                        )
                    };
                    if flow_js_utils::is_class_abstract(cx, &concretize, t)? {
                        self.has_abstract_construct = true;
                    }
                    if let Some(ctor_t) =
                        flow_js_utils::extract_class_ctor_t(&concretize, cx, this)?
                    {
                        self.construct_ts.push(ctor_t);
                    }
                    self.collect_class_statics(cx, this)
                }
                DefTInner::PolyT(deref!(PolyTData { t_out, .. })) => match t_out.deref() {
                    TypeInner::DefT(_, deref!(DefTInner::FunT(statics, ft))) => {
                        self.all_from_instances = false;
                        if !ft.strictness_kind.is_typescript_loose() {
                            self.has_flow_member = true;
                        }
                        self.strictness_kind = self.strictness_kind.join(ft.strictness_kind);
                        self.call_ts.push(t.dupe());
                        let concrete_statics =
                            FlowJs::possible_concrete_types_for_inspection_with_env(
                                cx,
                                self.env,
                                self.trace,
                                reason_of_t(statics),
                                statics,
                            )?;
                        for s in flatten(concrete_statics) {
                            if !self.collect(cx, &s, true)? {
                                return Ok(false);
                            }
                        }
                        Ok(true)
                    }
                    TypeInner::DefT(_, deref!(DefTInner::ClassT(this))) => {
                        let concretize = |cx: &mut Context<'_>, ty: &Type| {
                            FlowJs::possible_concrete_types_for_inspection_with_env(
                                cx,
                                self.env,
                                self.trace,
                                reason_of_t(ty),
                                ty,
                            )
                        };
                        if flow_js_utils::is_class_value(t) {
                            if flow_js_utils::is_class_abstract(cx, &concretize, t)? {
                                self.has_abstract_construct = true;
                            }
                            self.construct_ts
                                .extend(flow_js_utils::class_value_construct_t(
                                    &concretize,
                                    cx,
                                    t,
                                )?);
                            return self.collect_class_statics(cx, this);
                        }
                        Ok(false)
                    }
                    _ => Ok(false),
                },
                DefTInner::NullT(_) if allow_proto => Ok(true),
                _ => Ok(false),
            },
            TypeInner::IntersectionT(_, rep) => {
                for member in rep.members_iter() {
                    let concrete = FlowJs::possible_concrete_types_for_inspection_with_env(
                        cx,
                        self.env,
                        self.trace,
                        reason_of_t(member),
                        member,
                    )?;
                    let [concrete] = concrete.as_slice() else {
                        return Ok(false);
                    };
                    if !self.collect(cx, concrete, allow_proto)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            TypeInner::ObjProtoT(_) | TypeInner::FunProtoT(_) | TypeInner::NullProtoT(_)
                if allow_proto =>
            {
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}

pub(super) fn normalize_apparent<'cx>(
    cx: &mut Context<'cx>,
    normalizer: &Normalizer<'_>,
    trace: Option<DepthTrace>,
    members: &[Type],
    target_class_id: Option<&ALocId>,
    allow_class_members: bool,
    target_is_ts_loose: bool,
) -> Result<Option<Type>, FlowJsException> {
    let mut collector = ApparentCollector {
        env: normalizer.env,
        trace,
        target_class_id,
        allow_class_members,
        seen_instances: BTreeSet::new(),
        slices: Vec::new(),
        call_ts: Vec::new(),
        construct_ts: Vec::new(),
        has_abstract_construct: false,
        has_flow_exact: false,
        has_inexact: false,
        all_from_instances: true,
        has_flow_member: false,
        strictness_kind: TypeStrictnessKind::Flow,
    };
    for member in members {
        if !collector.collect(cx, member, false)? {
            return Ok(None);
        }
    }
    let slice_reason = mk_reason(None, normalizer.reason.loc().dupe());
    let policy = ApparentPolicy(normalizer);
    let (props, mut flags, mut strictness_kind) = match collector
        .slices
        .into_iter()
        .reduce(|acc, s| slice_utils::intersect_slices(cx, &policy, &slice_reason, &acc, &s))
    {
        Some(merged) => (
            merged.props,
            merged.flags,
            merged.strictness_kind.join(collector.strictness_kind),
        ),
        None => {
            if collector.call_ts.is_empty() && collector.construct_ts.is_empty() {
                return Ok(None);
            }
            (
                properties::PropertiesMap::new(),
                Flags {
                    obj_kind: ObjKind::Inexact,
                    react_dro: None,
                },
                collector.strictness_kind,
            )
        }
    };
    // When checking a mixed Flow + TS intersection against a Flow target, do not let a TS
    // member weaken Flow exactness or mutable-property invariance on the merged result.
    if !target_is_ts_loose && collector.has_flow_member {
        strictness_kind = TypeStrictnessKind::Flow;
    }
    // TS object types carry `ObjKind::Exact` with `TypeScriptLoose` even though they are open;
    // when no Flow-exact object is present, downgrade to inexact if another member is inexact
    // or if Flow strictness applies (so an open TS object never becomes Flow-exact).
    if matches!(flags.obj_kind, ObjKind::Exact)
        && !collector.has_flow_exact
        && (collector.has_inexact || !strictness_kind.is_typescript_loose())
    {
        flags.obj_kind = ObjKind::Inexact;
    }

    let call_t = match collector.call_ts.as_slice() {
        [] => None,
        [single] => Some(cx.make_call_prop(single.dupe())),
        [c0, c1, rest @ ..] => {
            let inter = Type::new(TypeInner::IntersectionT(
                normalizer.reason.dupe(),
                inter_rep::make(c0.dupe(), c1.dupe(), rest.iter().duped().collect()),
            ));
            Some(cx.make_call_prop(inter))
        }
    };
    let construct_t =
        flow_js_utils::combine_construct_ts(collector.construct_ts).map(|t| cx.make_call_prop(t));

    let own_props = cx.generate_property_map(props);
    let proto = Type::new(TypeInner::ObjProtoT(normalizer.reason.dupe()));
    if construct_t.is_some() || collector.all_from_instances {
        let empty_props = cx.generate_property_map(properties::PropertiesMap::new());
        let inst_dicts = obj_type::get_dicts(&flags.obj_kind).to_vec().into();
        let inst = InstanceT::new(InstanceTInner {
            static_: proto.dupe(),
            super_: proto,
            implements: Rc::from([]),
            inst: InstType::new(InstTypeInner {
                class_id: ALocId::none(),
                class_name: None,
                type_args: Rc::from([]),
                own_props,
                proto_props: empty_props.dupe(),
                inst_call_t: call_t,
                inst_construct_t: construct_t,
                initialized_fields: FlowOrdSet::new(),
                initialized_static_fields: FlowOrdSet::new(),
                inst_kind: InstanceKind::InterfaceKind {
                    inline: true,
                    reject_primitives: false,
                },
                inst_dicts,
                class_private_fields: empty_props.dupe(),
                class_private_static_fields: empty_props.dupe(),
                class_private_methods: empty_props.dupe(),
                class_private_static_methods: empty_props,
                inst_react_dro: flags.react_dro,
                inst_abstract: collector.has_abstract_construct,
                inst_abstract_props: FlowOrdSet::new(),
                strictness_kind,
                sliced_origin: None,
            }),
        });
        return Ok(Some(Type::new(TypeInner::DefT(
            normalizer.reason.dupe(),
            DefT::new(DefTInner::InstanceT(Rc::new(inst))),
        ))));
    }

    Ok(Some(slice_utils::mk_object_type(
        cx,
        normalizer.reason,
        false,
        true,
        None,
        OpKind::CreateElement,
        &flags,
        call_t,
        own_props,
        proto,
        spread_empty(),
        strictness_kind,
        ObjLiteral::NonLiteral,
    )))
}
