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
use std::sync::Arc;
use std::sync::LazyLock;

use dupe::Dupe;
use dupe::IterDupedExt;
use flow_aloc::ALoc;
use flow_aloc::ALocId;
use flow_common::polarity::Polarity;
use flow_common::reason::Name;
use flow_common::reason::Reason;
use flow_common::reason::VirtualReasonDesc;
use flow_common::reason::code_desc_of_expression;
use flow_common::subst_name::SubstName;
use flow_common_utils::utils_js;
use flow_data_structure_wrapper::ord_map::FlowOrdMap;
use flow_data_structure_wrapper::ord_set::FlowOrdSet;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_lazy::ContextFamily;
use flow_parser::ast;
use flow_parser_utils::signature_utils;
use flow_typing_context::Context;
use flow_typing_context::ContextId;
use flow_typing_errors::error_message::EArithmeticOperandData;
use flow_typing_errors::error_message::EBuiltinModuleLookupFailedData;
use flow_typing_errors::error_message::EBuiltinNameLookupFailedData;
use flow_typing_errors::error_message::EIncompatibleTypeData;
use flow_typing_errors::error_message::EIncompatibleTypesWithUseOpData;
use flow_typing_errors::error_message::EInvalidBinaryArithData;
use flow_typing_errors::error_message::EPropNotFoundInSubtypingData;
use flow_typing_errors::error_message::EPropNotReadableData;
use flow_typing_errors::error_message::ETupleElementNotReadableData;
use flow_typing_errors::error_message::ETupleElementNotWritableData;
use flow_typing_errors::error_message::ETupleNonIntegerIndexData;
use flow_typing_errors::error_message::ETupleOutOfBoundsData;
use flow_typing_errors::error_message::ETupleRequiredAfterOptionalData;
use flow_typing_errors::error_message::EUmdGlobalValueInModuleData;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::error_message::ErrorTypeReferenceData;
use flow_typing_errors::error_message::ErrorTypeReferenceWithLocData;
use flow_typing_errors::error_message::IncompatibleUpperData;
use flow_typing_errors::intermediate_error_types::Explanation;
use flow_typing_errors::intermediate_error_types::ExpressionFunctionKind;
use flow_typing_errors::intermediate_error_types::ExpressionReferenceData;
use flow_typing_errors::intermediate_error_types::ExpressionReferenceKind;
use flow_typing_errors::intermediate_error_types::TupleElementReferenceData;
use flow_typing_errors::intermediate_error_types::TypeGuardReferenceData;
use flow_typing_errors::intermediate_error_types::TypeGuardReferenceKind;
use flow_typing_errors::intermediate_error_types::ValueAsTypeReference;
use flow_typing_flow_js_env::FlowJsEnv;
use flow_typing_generics::GenericId;
use flow_typing_type::type_::ArrLiteral;
use flow_typing_type::type_::Chain;
use flow_typing_type::type_::ChainLink;
use flow_typing_type::type_::ClassExtendsCheckData;
use flow_typing_type::type_::ClassImplementsCheckData;
use flow_typing_type::type_::ComponentRestParamCompatibilityData;
use flow_typing_type::type_::ConcretizeTData;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::DepthTrace;
use flow_typing_type::type_::EvalMappedTypeData;
use flow_typing_type::type_::GenericTData;
use flow_typing_type::type_::GetPropTData;
use flow_typing_type::type_::InstType;
use flow_typing_type::type_::InstanceKind;
use flow_typing_type::type_::InstanceT;
use flow_typing_type::type_::MergedDeclarationData;
use flow_typing_type::type_::MethodTData;
use flow_typing_type::type_::MixedFlavor;
use flow_typing_type::type_::NamedSymbol;
use flow_typing_type::type_::NumberLiteral;
use flow_typing_type::type_::ObjLiteral;
use flow_typing_type::type_::ObjType;
use flow_typing_type::type_::ObjectRestData;
use flow_typing_type::type_::PolyTData;
use flow_typing_type::type_::QualifiedMeaning;
use flow_typing_type::type_::ROArrayATData;
use flow_typing_type::type_::Specialization;
use flow_typing_type::type_::ThisInstanceTData;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeAppTData;
use flow_typing_type::type_::TypeGuard;
use flow_typing_type::type_::TypeGuardInner;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::TypeParam;
use flow_typing_type::type_::TypeStrictnessKind;
use flow_typing_type::type_::UnaryArithKind;
use flow_typing_type::type_::UniqueSymbolTData;
use flow_typing_type::type_::UseOp;
use flow_typing_type::type_::arith_kind::ArithKind;
use flow_typing_type::type_::constraint::Constraints;
use flow_typing_type::type_::empty_t;
use flow_typing_type::type_::inter_rep;
use flow_typing_type::type_::properties;
use flow_typing_type::type_::type_or_type_desc::ErrorTypeDesc;
use flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT;
use flow_typing_type::type_::unknown_use;
use flow_typing_type::type_util;
use flow_typing_type::type_util::reason_of_t;
use flow_utils_concurrency::job_error::JobError;
use vec1::Vec1;

/// Syntactic identity of a type parameter or indexed access thereof, used to
/// match a conditional type's check type against occurrences in its true branch
/// without forcing lazy tvars during annotation conversion or signature merge.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ImpliedConstraintKey {
    Generic(GenericId),
    Property(Box<ImpliedConstraintKey>, Name),
    Element(Box<ImpliedConstraintKey>, Box<ImpliedIndexKey>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ImpliedIndexKey {
    Key(ImpliedConstraintKey),
    SingletonStr(FlowSmolStr),
    SingletonNum(NumberLiteral),
}

#[derive(Debug, Clone)]
pub struct ImpliedIndexedConstraint {
    key: ImpliedConstraintKey,
    constraint: Type,
    /// Each free `SubstName` in `constraint` paired with the `GenericId` bound
    /// to it at the conditional site, so `constraint` is never spliced inside
    /// an inner binder that shadows one of its free variables.
    free_generics: Vec<(SubstName, Option<GenericId>)>,
}

/// TypeScript's implied constraint of a conditional type (`getImpliedConstraint`):
/// either a bare type parameter `T` (narrowed via `narrow_tparam`) or an indexed
/// access `T["k"]` / `T[K]` (narrowed via `Destructor::Substitution`), including
/// through unary non-optional covariant/invariant tuple wrappers `[X] extends [Y]`.
pub enum ImpliedConstraint {
    TParam(SubstName, Type),
    Indexed(ImpliedIndexedConstraint),
}

/// The `GenericId` of a type parameter binding in a `tparams_map` entry, including
/// one wrapped in an intersection by `narrow_tparam`.
pub fn generic_id_of_t(t: &Type) -> Option<GenericId> {
    match t.deref() {
        TypeInner::GenericT(g) => Some(g.id.clone()),
        TypeInner::IntersectionT(_, rep) => rep.members_iter().find_map(generic_id_of_t),
        _ => None,
    }
}

fn unwrap_distributive_bound(
    t: &Type,
    distributive_tparams: Option<&FlowOrdSet<GenericId>>,
) -> Option<ImpliedConstraintKey> {
    match t.deref() {
        TypeInner::IntersectionT(_, rep) => rep
            .members_iter()
            .find_map(|m| unwrap_distributive_bound(m, distributive_tparams)),
        _ => implied_constraint_key(t, distributive_tparams),
    }
}

pub fn implied_constraint_key(
    t: &Type,
    distributive_tparams: Option<&FlowOrdSet<GenericId>>,
) -> Option<ImpliedConstraintKey> {
    use flow_typing_type::type_::Destructor;
    match t.deref() {
        TypeInner::AnnotT(_, inner, _) => implied_constraint_key(inner, distributive_tparams),
        TypeInner::GenericT(g) => {
            if distributive_tparams.is_some_and(|set| set.contains(&g.id)) {
                unwrap_distributive_bound(&g.bound, distributive_tparams)
            } else {
                Some(ImpliedConstraintKey::Generic(g.id.clone()))
            }
        }
        TypeInner::EvalT {
            type_, defer_use_t, ..
        } => match defer_use_t.2.deref() {
            Destructor::Substitution { .. } => implied_constraint_key(type_, distributive_tparams),
            Destructor::PropertyType { name } => Some(ImpliedConstraintKey::Property(
                Box::new(implied_constraint_key(type_, distributive_tparams)?),
                name.dupe(),
            )),
            Destructor::ElementType { index_type } => {
                let obj = Box::new(implied_constraint_key(type_, distributive_tparams)?);
                match implied_index_key(index_type, distributive_tparams)? {
                    ImpliedIndexKey::SingletonStr(s) => {
                        Some(ImpliedConstraintKey::Property(obj, Name::new(s)))
                    }
                    idx => Some(ImpliedConstraintKey::Element(obj, Box::new(idx))),
                }
            }
            _ => None,
        },
        _ => None,
    }
}

fn implied_index_key(
    t: &Type,
    distributive_tparams: Option<&FlowOrdSet<GenericId>>,
) -> Option<ImpliedIndexKey> {
    match t.deref() {
        TypeInner::AnnotT(_, inner, _) => implied_index_key(inner, distributive_tparams),
        TypeInner::DefT(_, d) => match d.deref() {
            DefTInner::SingletonStrT { value, .. } => {
                Some(ImpliedIndexKey::SingletonStr(value.dupe()))
            }
            DefTInner::SingletonNumT { value, .. } => {
                Some(ImpliedIndexKey::SingletonNum(value.dupe()))
            }
            _ => None,
        },
        _ => Some(ImpliedIndexKey::Key(implied_constraint_key(
            t,
            distributive_tparams,
        )?)),
    }
}

/// Computes the implied constraint of a conditional type's true branch from its
/// converted `check_t` and `extends_t`. As in TypeScript, `any` and `unknown`
/// imply nothing.
pub fn implied_constraint(
    cx: &mut Context,
    check_t: &Type,
    extends_t: &Type,
    distributive_tparams: Option<&FlowOrdSet<GenericId>>,
    lookup_generic_id: impl Fn(&SubstName) -> Option<GenericId>,
) -> Option<ImpliedConstraint> {
    use flow_typing_type::type_::ArrType;

    fn unwrap_unary_tuple(t: &Type) -> Option<&Type> {
        match t.deref() {
            TypeInner::DefT(_, d)
                if let DefTInner::ArrT(arr) = d.deref()
                    && let ArrType::TupleAT(tuple) = arr.deref()
                    && !tuple.inexact
                    && tuple.rest.is_none()
                    && let [elem] = tuple.elements.as_ref()
                    && !elem.optional
                    && elem.polarity != Polarity::Negative =>
            {
                Some(&elem.t)
            }
            _ => None,
        }
    }

    fn unwrap_annot(mut t: &Type) -> &Type {
        while let TypeInner::AnnotT(_, inner, _) = t.deref() {
            t = inner;
        }
        t
    }

    let mut check = check_t;
    let mut extends = extends_t;
    while let (Some(c), Some(e)) = (unwrap_unary_tuple(check), unwrap_unary_tuple(extends)) {
        check = c;
        extends = e;
    }
    match extends.deref() {
        TypeInner::AnyT(..) => return None,
        TypeInner::DefT(_, d)
            if matches!(
                d.deref(),
                DefTInner::MixedT(MixedFlavor::MixedEverything, _)
            ) =>
        {
            return None;
        }
        _ => {}
    }
    if let TypeInner::GenericT(g) = unwrap_annot(check).deref() {
        if lookup_generic_id(&g.name).as_ref() == Some(&g.id) {
            return Some(ImpliedConstraint::TParam(g.name.dupe(), extends.dupe()));
        }
        return None;
    }
    let key = implied_constraint_key(check, distributive_tparams)?;
    match key {
        ImpliedConstraintKey::Property(..) | ImpliedConstraintKey::Element(..) => {
            let free_generics = crate::type_subst::free_var_finder(cx, None, extends)
                .into_iter()
                .map(|name| {
                    let id = lookup_generic_id(&name);
                    (name, id)
                })
                .collect();
            Some(ImpliedConstraint::Indexed(ImpliedIndexedConstraint {
                key,
                constraint: extends.dupe(),
                free_generics,
            }))
        }
        ImpliedConstraintKey::Generic(_) => None,
    }
}

/// Wrap an indexed-access type in `Destructor::Substitution` if any enclosing
/// conditional true branch established an uncaptured implied constraint for it.
pub fn apply_implied_indexed_constraints(
    cx: &mut Context,
    constraints: &[ImpliedIndexedConstraint],
    distributive_tparams: Option<&FlowOrdSet<GenericId>>,
    lookup_generic_id: impl Fn(&SubstName) -> Option<GenericId>,
    t: Type,
) -> Type {
    use flow_typing_type::type_::Destructor;
    use flow_typing_type::type_::TypeDestructorT;
    use flow_typing_type::type_::TypeDestructorTInner;

    let Some(key) = implied_constraint_key(&t, distributive_tparams) else {
        return t;
    };
    if !matches!(
        key,
        ImpliedConstraintKey::Property(..) | ImpliedConstraintKey::Element(..)
    ) {
        return t;
    }
    let matched: Vec<Type> = constraints
        .iter()
        .filter(|entry| {
            entry.key == key
                && entry
                    .free_generics
                    .iter()
                    .all(|(name, orig_id)| lookup_generic_id(name) == *orig_id)
        })
        .map(|entry| entry.constraint.dupe())
        .collect();
    let reason = reason_of_t(&t).dupe();
    let constraint = match matched.as_slice() {
        [] => return t,
        [c] => c.dupe(),
        [c0, c1, rest @ ..] => Type::new(TypeInner::IntersectionT(
            reason.dupe(),
            inter_rep::make(c0.dupe(), c1.dupe(), rest.iter().duped().collect()),
        )),
    };
    crate::flow_cache::eval::id(
        cx,
        t,
        TypeDestructorT::new(TypeDestructorTInner(
            unknown_use(),
            reason,
            Rc::new(Destructor::Substitution { constraint }),
        )),
    )
}

/// Resolves [body], the body of a type alias, to the type it stands for, through the aliases it
/// only names, as `B` is named in `type A = B`. Returns that type, and the location of the
/// declaration at the end of the chain: the last alias, or the opaque type (a `@flowCustomError`
/// alias is one too), class, interface or enum it names.
pub fn unaliased_type_alias_body<'cx>(cx: &mut Context<'cx>, body: &Type) -> (Type, Option<ALoc>) {
    use flow_typing_type::type_::nominal;

    let t = cx.find_resolved(body);
    let loc = match t.deref() {
        TypeInner::NominalT { nominal_type, .. } => match &nominal_type.nominal_id {
            nominal::Id::UserDefinedOpaqueTypeId(
                deref!(nominal::UserDefinedOpaqueTypeIdData(aloc_id, _,)),
            ) => Some(aloc_id.0.dupe()),
            _ => Some(reason_of_t(&t).loc().dupe()),
        },
        _ if let Some(VirtualReasonDesc::RTypeAlias(deref!((_, Some(name_loc), _)))) =
            reason_of_t(&t).desc(false) =>
        {
            Some(name_loc.dupe())
        }
        TypeInner::DefT(_, def_t)
            if matches!(
                def_t.deref(),
                DefTInner::InstanceT(_) | DefTInner::EnumValueT(_)
            ) =>
        {
            Some(reason_of_t(&t).loc().dupe())
        }
        _ => None,
    };
    (t, loc)
}

// Does [t] carry an [abstract] bit? Any-abstract over both connectives: a
// union may be the abstract branch at runtime (the iteration over
// [concretize]'s split), and an intersection IS abstract if any branch is.
// [concretize] handles the wrappers ([AnnotT], [TypeAppT], unions, resolved
// tvars, etc.), so only the structural forms remain here.
pub fn is_class_abstract(
    cx: &mut Context<'_>,
    concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    t: &Type,
) -> Result<bool, FlowJsException> {
    // An interface inherits the construct signatures of the interfaces and class
    // values it extends ([collect_construct_ts]), and with them their abstractness.
    fn super_is_abstract(
        cx: &mut Context<'_>,
        concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
        inst: &InstType,
        super_: &Type,
    ) -> Result<bool, FlowJsException> {
        if !matches!(inst.inst_kind, InstanceKind::InterfaceKind { .. }) {
            return Ok(false);
        }
        for t in concretize(cx, super_)? {
            let is_abstract = match t.deref() {
                // A class's instance type has no construct signature.
                TypeInner::DefT(_, def_t)
                    if let DefTInner::InstanceT(inst_t) = def_t.deref()
                        && matches!(inst_t.inst.inst_kind, InstanceKind::InterfaceKind { .. }) =>
                {
                    inst_t.inst.inst_abstract
                        || super_is_abstract(cx, concretize, &inst_t.inst, &inst_t.super_)?
                }
                TypeInner::IntersectionT(_, rep) => {
                    let mut any = false;
                    for m in rep.members_iter() {
                        if super_is_abstract(cx, concretize, inst, m)? {
                            any = true;
                            break;
                        }
                    }
                    any
                }
                _ if is_class_value(&t) => is_class_abstract(cx, concretize, &t)?,
                _ => false,
            };
            if is_abstract {
                return Ok(true);
            }
        }
        Ok(false)
    }
    for t in concretize(cx, t)? {
        let is_abstract = match t.deref() {
            TypeInner::DefT(_, def_t) if let DefTInner::InstanceT(inst_t) = def_t.deref() => {
                inst_t.inst.inst_abstract
                    || super_is_abstract(cx, concretize, &inst_t.inst, &inst_t.super_)?
            }
            TypeInner::ThisInstanceT(deref!(ThisInstanceTData { instance, .. })) => {
                instance.inst.inst_abstract
                    || super_is_abstract(cx, concretize, &instance.inst, &instance.super_)?
            }
            TypeInner::DefT(_, def_t) if let DefTInner::ClassT(inner) = def_t.deref() => {
                is_class_abstract(cx, concretize, inner)?
            }
            TypeInner::DefT(_, def_t)
                if let DefTInner::PolyT(deref!(PolyTData { t_out, .. })) = def_t.deref() =>
            {
                is_class_abstract(cx, concretize, t_out)?
            }
            TypeInner::GenericT(deref!(GenericTData { bound, .. })) => {
                is_class_abstract(cx, concretize, bound)?
            }
            TypeInner::IntersectionT(_, rep) => {
                let mut any = false;
                for m in rep.members_iter() {
                    if is_class_abstract(cx, concretize, m)? {
                        any = true;
                        break;
                    }
                }
                any
            }
            _ => false,
        };
        if is_abstract {
            return Ok(true);
        }
    }
    Ok(false)
}

// Both writer pipelines ([type_annotation.rs] and [type_sig_merge.rs]) store
// the raw funtype produced by their respective signature lowering. Subtyping
// requires the construct-sig form (unbound [this_t], optional [return_t]
// override), so consumers normalize on read. Centralizing the normalize here
// keeps the "always normalize on read" invariant in one place rather than
// open-coded at each call site.
// (Lives here rather than [type_util.rs] because [Context] sits above
// [TypeUtil] in the build graph.)
pub fn read_construct_t<'cx>(cx: &mut Context<'cx>, id: i32) -> Type {
    flow_typing_type::type_util::normalize_construct_sig(None, cx.find_call(id))
}

// Walk a type, collecting all [inst_construct_t]s reachable through interface
// inheritance ([super]) and the standard set of wrappers. Returns sigs in
// source order: own sigs first, then sigs inherited via [extends]
// (derived-first). Order is preserved so callers can rely on a stable shape
// when overload resolution is order-sensitive (e.g. [infer]'s overload pick).
// Only [InterfaceKind] walks [super]; class [inst_kind]s use the
// [proto_props.constructor] mechanism handled by [extract_class_ctor_t]. An
// interface that extends a class value (`interface I extends typeof C`) inherits
// the class's constructor ([class_value_construct_t]).
pub fn collect_construct_ts<'cx>(
    concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    cx: &mut Context<'cx>,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    fn go_super<'cx>(
        concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
        cx: &mut Context<'cx>,
        mut acc: Vec<Type>,
        super_: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        for t in concretize(cx, super_)? {
            acc = match t.deref() {
                TypeInner::IntersectionT(_, rep) => {
                    for member in rep.members_iter() {
                        acc = go_super(concretize, cx, acc, member)?;
                    }
                    acc
                }
                _ if is_class_value(&t) => {
                    acc.extend(class_value_construct_t(concretize, cx, &t)?);
                    acc
                }
                _ => go(concretize, cx, acc, &t)?,
            };
        }
        Ok(acc)
    }
    fn go<'cx>(
        concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
        cx: &mut Context<'cx>,
        mut acc: Vec<Type>,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        match t.deref() {
            TypeInner::ObjProtoT(_) | TypeInner::FunProtoT(_) | TypeInner::NullProtoT(_) => {
                return Ok(acc);
            }
            TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::NullT(_)) => {
                return Ok(acc);
            }
            _ => {}
        }
        for t in concretize(cx, t)? {
            acc = match t.deref() {
                TypeInner::DefT(_, def_t) if let DefTInner::ClassT(inner) = def_t.deref() => {
                    go(concretize, cx, acc, inner)?
                }
                TypeInner::DefT(_, def_t) if let DefTInner::InstanceT(inst_t) = def_t.deref() => {
                    if let Some(id) = inst_t.inst.inst_construct_t {
                        acc.push(read_construct_t(cx, id));
                    }
                    match &inst_t.inst.inst_kind {
                        InstanceKind::InterfaceKind { .. } => {
                            go_super(concretize, cx, acc, &inst_t.super_)?
                        }
                        _ => acc,
                    }
                }
                TypeInner::ThisInstanceT(deref!(ThisInstanceTData { instance, .. })) => {
                    if let Some(id) = instance.inst.inst_construct_t {
                        acc.push(read_construct_t(cx, id));
                    }
                    match &instance.inst.inst_kind {
                        InstanceKind::InterfaceKind { .. } => {
                            go_super(concretize, cx, acc, &instance.super_)?
                        }
                        _ => acc,
                    }
                }
                TypeInner::GenericT(deref!(GenericTData { bound, .. })) => {
                    go(concretize, cx, acc, bound)?
                }
                TypeInner::IntersectionT(_, rep) => {
                    for member in rep.members_iter() {
                        acc = go(concretize, cx, acc, member)?;
                    }
                    acc
                }
                _ => acc,
            };
        }
        Ok(acc)
    }
    go(concretize, cx, Vec::new(), t)
}

// Whether [t] is the value of a class (`typeof C`), as opposed to an interface or
// an instance type.
pub fn is_class_value(t: &Type) -> bool {
    let class_t = match t.deref() {
        TypeInner::DefT(_, def_t) if let DefTInner::PolyT(poly_t) = def_t.deref() => &poly_t.t_out,
        _ => t,
    };
    let TypeInner::DefT(_, def_t) = class_t.deref() else {
        return false;
    };
    let DefTInner::ClassT(this) = def_t.deref() else {
        return false;
    };
    let inst_kind = match this.deref() {
        TypeInner::DefT(_, def_t) if let DefTInner::InstanceT(inst_t) = def_t.deref() => {
            &inst_t.inst.inst_kind
        }
        TypeInner::ThisInstanceT(deref!(ThisInstanceTData { instance, .. })) => {
            &instance.inst.inst_kind
        }
        _ => return false,
    };
    !matches!(inst_kind, InstanceKind::InterfaceKind { .. })
}

// The construct signature of a class value ([is_class_value]): its constructor,
// generic over the class's type parameters when the class is polymorphic.
pub fn class_value_construct_t<'cx>(
    concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    cx: &mut Context<'cx>,
    t: &Type,
) -> Result<Option<Type>, FlowJsException> {
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::poly;
    if !is_class_value(t) {
        return Ok(None);
    }
    match t.deref() {
        TypeInner::DefT(_, def_t) if let DefTInner::ClassT(this) = def_t.deref() => {
            extract_class_ctor_t(concretize, cx, this)
        }
        TypeInner::DefT(r, def_t)
            if let DefTInner::PolyT(poly_t) = def_t.deref()
                && let TypeInner::DefT(_, class_t) = poly_t.t_out.deref()
                && let DefTInner::ClassT(this) = class_t.deref() =>
        {
            Ok(extract_class_ctor_t(concretize, cx, this)?.map(|ctor| {
                Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::PolyT(Box::new(PolyTData {
                        t_out: ctor,
                        id: poly::Id::generate_id(),
                        ..(**poly_t).clone()
                    }))),
                ))
            }))
        }
        _ => Ok(None),
    }
}

// The type of the `prototype` property an interface-typed constructor value
// declares, searched through the same wrappers and [extends] as
// [collect_construct_ts]. It stands in for the instance where a value has no
// construct signature: TypeScript's `SymbolConstructor` has a `prototype` but no
// `new`, yet `x instanceof Symbol` narrows and `declare class C extends Symbol`
// has an instance to inherit.
pub fn collect_prototype_t<'cx>(
    concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    cx: &mut Context<'cx>,
    t: &Type,
) -> Result<Option<Type>, FlowJsException> {
    fn go<'cx>(
        concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
        cx: &mut Context<'cx>,
        name: &Name,
        t: &Type,
    ) -> Result<Option<Type>, FlowJsException> {
        use flow_typing_type::type_::property;

        match t.deref() {
            TypeInner::ObjProtoT(_) | TypeInner::FunProtoT(_) | TypeInner::NullProtoT(_) => {
                return Ok(None);
            }
            TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::NullT(_)) => {
                return Ok(None);
            }
            _ => {}
        }
        for t in concretize(cx, t)? {
            let (inst, super_) = match t.deref() {
                TypeInner::DefT(_, def_t) if let DefTInner::InstanceT(inst_t) = def_t.deref() => {
                    (&inst_t.inst, &inst_t.super_)
                }
                TypeInner::ThisInstanceT(deref!(ThisInstanceTData { instance, .. })) => {
                    (&instance.inst, &instance.super_)
                }
                TypeInner::GenericT(deref!(GenericTData { bound, .. })) => {
                    if let Some(prototype) = go(concretize, cx, name, bound)? {
                        return Ok(Some(prototype));
                    }
                    continue;
                }
                TypeInner::IntersectionT(_, rep) => {
                    for member in rep.members_iter() {
                        if let Some(prototype) = go(concretize, cx, name, member)? {
                            return Ok(Some(prototype));
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            if !matches!(inst.inst_kind, InstanceKind::InterfaceKind { .. }) {
                continue;
            }
            for props in [inst.own_props.dupe(), inst.proto_props.dupe()] {
                if let Some(prop) = cx.get_prop(props, name)
                    && let Some(prototype) = property::read_t(&prop)
                {
                    // As in TypeScript, a `prototype` of type `any` says nothing
                    // about the instance.
                    if concretize(cx, &prototype)?.iter().all(|t| {
                        matches!(t.deref(), TypeInner::AnyT(..) | TypeInner::PlaceholderT(_))
                    }) {
                        return Ok(None);
                    }
                    return Ok(Some(prototype));
                }
            }
            if let Some(prototype) = go(concretize, cx, name, super_)? {
                return Ok(Some(prototype));
            }
        }
        Ok(None)
    }
    go(
        concretize,
        cx,
        &Name::new(FlowSmolStr::new_inline("prototype")),
        t,
    )
}

// Whether a value can be extended: it has a construct signature, or failing
// that, a `prototype` ([collect_prototype_t]).
pub fn is_inheritable<'cx>(
    concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    cx: &mut Context<'cx>,
    t: &Type,
) -> Result<bool, FlowJsException> {
    let has_construct_ts = match t.deref() {
        TypeInner::IntersectionT(_, rep) => match intersection_members(concretize, cx, rep)? {
            IntersectionMembers::Any(_) => true,
            IntersectionMembers::Constructors(constructors) => !constructors.is_empty(),
        },
        _ => !collect_construct_ts(concretize, cx, t)?.is_empty(),
    };
    Ok(has_construct_ts || collect_prototype_t(concretize, cx, t)?.is_some())
}

// What a class extending a value gets from the value's construct signatures:
// the signatures, which the class inherits as its `constructor`, and the types
// its base instance is made of.
#[derive(Default)]
struct ConstructBase {
    construct_ts: Vec<Type>,
    base_ts: Vec<Type>,
}

// TypeScript's `isMixinConstructorType`: `construct_ts` is a single signature
// that is not generic and takes nothing but a rest parameter of type `any` or
// `any[]`. The signatures are the ones not yet concretized, so that a generic
// one is still a [PolyT].
fn is_mixin_constructor<'cx>(
    concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    cx: &mut Context<'cx>,
    construct_ts: &[Type],
) -> Result<bool, FlowJsException> {
    use flow_typing_type::type_::ArrType;
    use flow_typing_type::type_::ArrayATData;
    use flow_typing_type::type_::FunRestParam;

    let overloads: Vec<Type> = construct_ts
        .iter()
        .flat_map(|t| match t.deref() {
            TypeInner::IntersectionT(_, rep) => rep.members_iter().duped().collect::<Vec<_>>(),
            _ => vec![t.dupe()],
        })
        .collect();
    let [construct_t] = overloads.as_slice() else {
        return Ok(false);
    };
    let TypeInner::DefT(_, def_t) = construct_t.deref() else {
        return Ok(false);
    };
    let DefTInner::FunT(_, funtype) = def_t.deref() else {
        return Ok(false);
    };
    let (true, Some(FunRestParam(_, _, rest_t))) = (funtype.params.is_empty(), &funtype.rest_param)
    else {
        return Ok(false);
    };
    let is_any =
        |ts: &[Type]| !ts.is_empty() && ts.iter().all(|t| matches!(t.deref(), TypeInner::AnyT(..)));
    let rest_ts = concretize(cx, rest_t)?;
    if is_any(&rest_ts) {
        return Ok(true);
    }
    let [rest_t] = rest_ts.as_slice() else {
        return Ok(false);
    };
    let TypeInner::DefT(_, def_t) = rest_t.deref() else {
        return Ok(false);
    };
    let DefTInner::ArrT(arrtype) = def_t.deref() else {
        return Ok(false);
    };
    let (ArrType::ArrayAT(deref!(ArrayATData { elem_t, .. }))
    | ArrType::ROArrayAT(deref!(ROArrayATData { elem_t, .. }))) = arrtype.deref()
    else {
        return Ok(false);
    };
    Ok(is_any(&concretize(cx, elem_t)?))
}

// A member of an intersection that has construct signatures.
enum Constructor {
    // A class, by the instance its `ClassT` wraps. Its construct signature is
    // its constructor, which that instance carries. It is never looked up here:
    // a class without a constructor of its own inherits one up its extends
    // chain, which can lead back to the class extending the intersection.
    Class(Type),
    // Any other value with construct signatures ([collect_construct_ts]), not
    // yet concretized.
    Signatures(Vec<Type>),
    // A union of constructors.
    Union(Vec<Constructor>),
}

// The members of an intersection that have construct signatures, in order, an
// intersection nested in another one, through an alias say, contributing its
// members as in TypeScript; or the member of type `any` that, as in TypeScript,
// makes the whole intersection `any`. A generic class among them has been
// specialized already ([specialize_generic_class_members]).
enum IntersectionMembers {
    Any(Type),
    Constructors(Vec<Constructor>),
}

fn intersection_members<'cx>(
    concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    cx: &mut Context<'cx>,
    rep: &inter_rep::InterRep,
) -> Result<IntersectionMembers, FlowJsException> {
    // A member's concretizations, a generic or an opaque type standing for its bound, as it
    // does when a class extends it alone.
    fn concrete_member<'cx>(
        concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
        cx: &mut Context<'cx>,
        t: &Type,
    ) -> Result<Vec<Type>, FlowJsException> {
        let mut concrete = Vec::new();
        for t in concretize(cx, t)? {
            match t.deref() {
                TypeInner::GenericT(deref!(GenericTData { bound, .. })) => {
                    concrete.extend(concrete_member(concretize, cx, bound)?);
                }
                TypeInner::NominalT { nominal_type, .. }
                    if let Some(upper_t) = &nominal_type.upper_t =>
                {
                    concrete.extend(concrete_member(concretize, cx, upper_t)?);
                }
                _ => concrete.push(t),
            }
        }
        Ok(concrete)
    }
    // Each member's concretizations: one, or a union's alternatives.
    fn flatten<'cx>(
        concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
        cx: &mut Context<'cx>,
        t: &Type,
        members: &mut Vec<Vec<Type>>,
    ) -> Result<(), FlowJsException> {
        let concrete = concrete_member(concretize, cx, t)?;
        match concrete.as_slice() {
            [t] if let TypeInner::IntersectionT(_, rep) = t.deref() => {
                for member in rep.members_iter() {
                    flatten(concretize, cx, member, members)?;
                }
            }
            _ => members.push(concrete),
        }
        Ok(())
    }
    fn constructor<'cx>(
        concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
        cx: &mut Context<'cx>,
        t: &Type,
    ) -> Result<Option<Constructor>, FlowJsException> {
        match t.deref() {
            TypeInner::DefT(_, def_t) if let DefTInner::ClassT(this) = def_t.deref() => {
                Ok(Some(Constructor::Class(this.dupe())))
            }
            _ => {
                let construct_ts = collect_construct_ts(concretize, cx, t)?;
                Ok((!construct_ts.is_empty()).then_some(Constructor::Signatures(construct_ts)))
            }
        }
    }
    let mut members = Vec::new();
    for member in rep.members_iter() {
        flatten(concretize, cx, member, &mut members)?;
    }
    let mut constructors = Vec::new();
    for alternatives in members {
        // As in TypeScript, `any`, or a union with `any` among its alternatives, makes the
        // whole intersection `any`.
        if let Some(any) = alternatives
            .iter()
            .find(|t| matches!(t.deref(), TypeInner::AnyT(..) | TypeInner::PlaceholderT(_)))
        {
            return Ok(IntersectionMembers::Any(any.dupe()));
        }
        match alternatives.as_slice() {
            [] => {}
            [t] => constructors.extend(constructor(concretize, cx, t)?),
            // As in TypeScript, a union is a constructor when all of its
            // alternatives are, and constructs what one of them does.
            _ => {
                let mut union = Vec::new();
                for t in &alternatives {
                    union.push(constructor(concretize, cx, t)?);
                }
                if let Some(union) = union.into_iter().collect::<Option<Vec<_>>>() {
                    constructors.push(Constructor::Union(union));
                }
            }
        }
    }
    Ok(IntersectionMembers::Constructors(constructors))
}

// The intersection a class extends, with each generic class among its members
// specialized without type arguments by `specialize`, the way the extends clause
// specializes a generic class it names directly; an intersection nested in it,
// through an alias say, the same. `None` when it has no generic class.
pub fn specialize_generic_class_members<'cx>(
    concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    specialize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Type, FlowJsException>,
    cx: &mut Context<'cx>,
    t: &Type,
) -> Result<Option<Type>, FlowJsException> {
    let TypeInner::IntersectionT(r, rep) = t.deref() else {
        return Ok(None);
    };
    let mut specialized_any = false;
    let mut members = Vec::new();
    for member in rep.members_iter() {
        let specialized = match concretize(cx, member)?.as_slice() {
            [c] if let TypeInner::DefT(_, def_t) = c.deref()
                && let DefTInner::PolyT(deref!(PolyTData { t_out, .. })) = def_t.deref()
                && let TypeInner::DefT(_, def_t) = t_out.deref()
                && let DefTInner::ClassT(_) = def_t.deref() =>
            {
                Some(specialize(cx, c)?)
            }
            [c] => specialize_generic_class_members(concretize, specialize, cx, c)?,
            _ => None,
        };
        specialized_any |= specialized.is_some();
        members.push(specialized.unwrap_or_else(|| member.dupe()));
    }
    if !specialized_any {
        return Ok(None);
    }
    let mut members = members.into_iter();
    match (members.next(), members.next()) {
        (Some(t0), Some(t1)) => Ok(Some(Type::new(TypeInner::IntersectionT(
            r.dupe(),
            inter_rep::make(t0, t1, members.collect::<Vec<_>>().into()),
        )))),
        _ => Ok(None),
    }
}

// A member's construct signatures, concretized, and what the first one returns.
// A class gives the constructor it declares, which a derived class inherited
// otherwise, and its instance; a union gives what one of its alternatives does.
fn constructor_base<'cx>(
    concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    cx: &mut Context<'cx>,
    constructor: &Constructor,
) -> Result<(Vec<Type>, Option<Type>), FlowJsException> {
    match constructor {
        Constructor::Class(this) => {
            let mut construct_ts = Vec::new();
            for t in concretize(cx, this)? {
                let inst = match t.deref() {
                    TypeInner::DefT(_, def_t)
                        if let DefTInner::InstanceT(inst_t) = def_t.deref() =>
                    {
                        &inst_t.inst
                    }
                    TypeInner::ThisInstanceT(deref!(ThisInstanceTData { instance, .. })) => {
                        &instance.inst
                    }
                    _ => continue,
                };
                construct_ts.extend(
                    instance_constructor(cx, inst)
                        .and_then(|p| flow_typing_type::type_::property::read_t(&p)),
                );
            }
            Ok((construct_ts, Some(this.dupe())))
        }
        Constructor::Signatures(construct_ts) => {
            let mut concretized = Vec::new();
            for t in construct_ts {
                concretized.extend(concretize(cx, t)?);
            }
            let base = construct_return_ts(&concretized).into_iter().next();
            Ok((concretized, base))
        }
        Constructor::Union(alternatives) => {
            let mut bases = Vec::new();
            for alternative in alternatives {
                bases.push(constructor_base(concretize, cx, alternative)?.1);
            }
            let base = bases
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .and_then(|bases| {
                    let reason = flow_typing_type::type_util::reason_of_t(bases.first()?).dupe();
                    Some(flow_typing_type::type_util::union_of_ts(
                        reason, bases, None,
                    ))
                });
            Ok((Vec::new(), base))
        }
    }
}

// What a class extending an intersection gets, as TypeScript resolves the
// construct signatures of an intersection (`resolveIntersectionTypeMembers`):
// what each mixin constructor ([is_mixin_constructor]) returns, intersected
// with what the first other member with construct signatures returns, to make
// up the base instance. If every such member is a mixin, the first one is not
// treated as one. A mixin's return becomes part of a base only where Flow can
// extend it: an instance, or, in TypeScript compatibility mode, an object type,
// which the override check then accepts. A mixin returning
// anything else is an ordinary member, as when a class extends it alone. A
// class's construct signature is the constructor it declares.
//
// As TypeScript intersects them (`includeMixinType`), the parts of the base
// come in the order the members are written, so a member of an earlier part
// wins. The derived class constructs with the signatures of the member its
// instance comes from, which every part carries as its `constructor`, ahead of
// a mixin class's own: TypeScript takes all the members' signatures only when
// they return the same type (TS2510). A class that inherits its constructor has
// no signature to carry, and constructs with the first constructor in the base.
// `None` when no member has a construct signature.
fn intersection_construct_base<'cx>(
    concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    cx: &mut Context<'cx>,
    rep: &inter_rep::InterRep,
) -> Result<Option<ConstructBase>, FlowJsException> {
    let constructors = match intersection_members(concretize, cx, rep)? {
        IntersectionMembers::Any(any) => {
            return Ok(Some(ConstructBase {
                construct_ts: Vec::new(),
                base_ts: vec![any],
            }));
        }
        IntersectionMembers::Constructors(constructors) => constructors,
    };
    // Each member's construct signatures, concretized, and what the first one
    // returns.
    let mut members = Vec::new();
    for constructor in &constructors {
        members.push(constructor_base(concretize, cx, constructor)?);
    }
    let mut mixins = Vec::new();
    for (constructor, (construct_ts, base)) in constructors.iter().zip(&members) {
        let mixin = match (constructor, base) {
            (Constructor::Signatures(construct_ts), Some(base)) => {
                is_mixin_constructor(concretize, cx, construct_ts)?
                    && match concretize(cx, base)?.as_slice() {
                        [t] if let TypeInner::DefT(_, def_t) = t.deref() => match def_t.deref() {
                            DefTInner::InstanceT(_) => true,
                            DefTInner::ObjT(obj) => obj.strictness_kind.is_typescript_loose(),
                            _ => false,
                        },
                        _ => false,
                    }
            }
            (Constructor::Class(_), _) => is_mixin_constructor(concretize, cx, construct_ts)?,
            _ => false,
        };
        mixins.push(mixin);
    }
    if mixins.iter().all(|mixin| *mixin)
        && let Some(first) = mixins.first_mut()
    {
        *first = false;
    }
    let Some(primary) = mixins.iter().position(|mixin| !mixin) else {
        return Ok(None);
    };
    let base_ts = match &members[primary].1 {
        None => Vec::new(),
        Some(_) => members
            .iter()
            .zip(&mixins)
            .enumerate()
            .filter(|(i, (_, mixin))| **mixin || *i == primary)
            .filter_map(|(_, ((_, base), _))| base.dupe())
            .collect(),
    };
    Ok(Some(ConstructBase {
        construct_ts: members.swap_remove(primary).0,
        base_ts,
    }))
}

// The signatures of a construct type: each overload of an overloaded one.
fn overloads(construct_t: &Type) -> Vec<Type> {
    match construct_t.deref() {
        TypeInner::IntersectionT(_, rep) => rep.members_iter().duped().collect(),
        _ => vec![construct_t.dupe()],
    }
}

// What each construct signature returns, overloads flattened out, in the source
// order [collect_construct_ts] preserves.
fn construct_return_ts(construct_ts: &[Type]) -> Vec<Type> {
    construct_ts
        .iter()
        .flat_map(overloads)
        .filter_map(|construct_t| match construct_t.deref() {
            TypeInner::DefT(_, def_t) if let DefTInner::FunT(_, funtype) = def_t.deref() => {
                Some(funtype.return_t.dupe())
            }
            _ => None,
        })
        .collect()
}

/// Returns the instance types produced by all construct signatures reachable from `t`.
///
/// `concretize_sig` runs over each signature, each overload on its own, before
/// its return is read. A polymorphic signature is stored as a [PolyT] wrapping
/// the [FunT], which [construct_return_ts] does not match; concretizing it the
/// way an `instanceof` RHS is concretized instantiates the parameters first, so
/// `new <T>(v: T): Box<T>` contributes `Box<any>` instead of being dropped.
pub fn collect_construct_return_ts<'cx>(
    concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    concretize_sig: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    cx: &mut Context<'cx>,
    t: &Type,
) -> Result<Vec<Type>, FlowJsException> {
    let construct_ts = collect_construct_ts(concretize, cx, t)?
        .iter()
        .flat_map(overloads)
        .map(|t| concretize_sig(cx, &t))
        .collect::<Result<Vec<_>, _>>()?
        .concat();
    Ok(construct_return_ts(&construct_ts))
}

// A construct signature as a `constructor` method: same parameters, returning
// void. The instance `new` produces comes from the construction of a `ClassT`,
// which hands back the class being constructed only when the constructor
// itself returns a non-object — exactly how a class's own
// `constructor(): void` behaves, which stays as it is. Leaving the signature's
// return in place would make `new Derived()` the base's instance instead of
// the derived one.
fn void_returning(construct: &Type) -> Type {
    use flow_typing_type::type_::DefT;

    let rebuild = |t: &Type| match t.deref() {
        TypeInner::DefT(r, def_t)
            if let DefTInner::FunT(static_, ft) = def_t.deref()
                && !matches!(
                    ft.return_t.deref(),
                    TypeInner::DefT(_, return_t)
                        if matches!(return_t.deref(), DefTInner::VoidT(_) | DefTInner::TsVoidT)
                ) =>
        {
            let mut void_ft = (**ft).clone();
            void_ft.return_t = flow_typing_type::type_::void::make(r.dupe());
            void_ft.inferred_return_loc = flow_typing_type::type_::InferredReturnLoc::default();
            Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::FunT(static_.dupe(), Rc::new(void_ft))),
            ))
        }
        _ => t.dupe(),
    };
    match construct.deref() {
        TypeInner::IntersectionT(r, rep) => {
            let mut voided = rep.members_iter().map(rebuild);
            match (voided.next(), voided.next()) {
                (Some(t0), Some(t1)) => Type::new(TypeInner::IntersectionT(
                    r.dupe(),
                    inter_rep::make(t0, t1, voided.collect::<Vec<_>>().into()),
                )),
                _ => rebuild(construct),
            }
        }
        _ => rebuild(construct),
    }
}

// The instance a derived class inherits from when its base is a value with a
// construct signature: what the first signature returns, but re-pointed at the
// constructor object for the two things that live on the object rather than on
// the instance it returns — the statics and the construct signature itself.
//
// A class's statics are reached as `Class<instance>` -> `instance.static_`, so
// the derived class only inherits `Base.of` / `new Base()` if the instance it
// extends carries them. `node.js.flow`'s `declare class Buffer extends
// Uint8Array` needs both: `Buffer.from` resolves through `static_`, and
// `new Buffer()` through the `constructor` prototype method.
//
// A value without a construct signature contributes its `prototype` instead
// ([collect_prototype_t]): `node.js.flow`'s `declare class $SymbolReplModeMagic
// extends Symbol` extends TypeScript's `SymbolConstructor`, which has no `new`.
//
// An intersection's signatures are resolved as in TypeScript
// ([intersection_construct_base]); with mixins, the base instance is the
// intersection of what they and the first signature return, and every part of
// it is re-pointed at the whole intersection.
pub fn construct_base_instance<'cx>(
    concretize: &dyn Fn(
        &mut Context<'_>,
        &Type,
        Option<&Type>,
    ) -> Result<Vec<Type>, FlowJsException>,
    cx: &mut Context<'cx>,
    t: &Type,
    this: &Type,
) -> Result<Option<Type>, FlowJsException> {
    let concretize_fully = |cx: &mut Context<'_>, t: &Type| concretize(cx, t, None);
    let ConstructBase {
        construct_ts,
        base_ts,
    } = match t.deref() {
        TypeInner::IntersectionT(_, rep) => {
            intersection_construct_base(&concretize_fully, cx, rep)?.unwrap_or_default()
        }
        _ => {
            let construct_ts = collect_construct_ts(&concretize_fully, cx, t)?
                .iter()
                .map(|t| concretize_fully(cx, t))
                .collect::<Result<Vec<_>, _>>()?
                .concat();
            let base_ts = construct_return_ts(&construct_ts)
                .into_iter()
                .take(1)
                .collect();
            ConstructBase {
                construct_ts,
                base_ts,
            }
        }
    };
    let base_ts = if construct_ts.is_empty() && base_ts.is_empty() {
        let Some(prototype) = collect_prototype_t(&concretize_fully, cx, t)? else {
            return Ok(None);
        };
        vec![prototype]
    } else {
        base_ts
    };
    let construct = combine_construct_ts(construct_ts);
    let mut parts = Vec::new();
    for base in &base_ts {
        parts.push(repoint_base_instance(
            concretize,
            cx,
            base,
            t,
            this,
            construct.as_ref(),
        )?);
    }
    let mut parts = parts.into_iter();
    Ok(match (parts.next(), parts.next()) {
        (Some(t0), Some(t1)) => Some(Type::new(TypeInner::IntersectionT(
            flow_typing_type::type_util::reason_of_t(t).dupe(),
            inter_rep::make(t0, t1, parts.collect::<Vec<_>>().into()),
        ))),
        (base, _) => base,
    })
}

// One part of the instance a class extending the constructor value `t`
// inherits ([construct_base_instance]), re-pointed at `t`.
fn repoint_base_instance<'cx>(
    concretize: &dyn Fn(
        &mut Context<'_>,
        &Type,
        Option<&Type>,
    ) -> Result<Vec<Type>, FlowJsException>,
    cx: &mut Context<'cx>,
    base: &Type,
    t: &Type,
    this: &Type,
    construct: Option<&Type>,
) -> Result<Type, FlowJsException> {
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::InstTypeInner;
    use flow_typing_type::type_::InstanceTInner;
    use flow_typing_type::type_::Property;
    use flow_typing_type::type_::PropertyInner;

    // The return type arrives still wrapped in whatever the signature wrote —
    // an [AnnotT] over the interface, typically — and only the instance
    // underneath has the slots to re-point. A return that concretizes to
    // anything else, or to more than one thing, stands as it is.
    //
    // A `this`-typed member of that instance (`subarray(): this` on a typed
    // array) has to refer to the derived class, as it does when extending a
    // class. Concretize the return with the derived `this` so that any type
    // application reached through annotations, tvars, or evaluations is
    // this-specialized before it fixes its own `this`.
    let concrete = concretize(cx, base, Some(this))?;
    let [concrete] = concrete.as_slice() else {
        return Ok(base.dupe());
    };
    let TypeInner::DefT(base_reason, def_t) = concrete.deref() else {
        return Ok(base.dupe());
    };
    let DefTInner::InstanceT(instance) = def_t.deref() else {
        return Ok(base.dupe());
    };
    let inst = InstType::new(InstTypeInner {
        proto_props: match construct {
            // `new Derived()` resolves `constructor` as a prototype method —
            // the slot a class writes its own constructor into — so the
            // signature has to be reachable there. The instance itself is not a
            // constructor, so it gets no [inst_construct_t].
            Some(construct) => {
                let mut props = cx.find_props(instance.inst.proto_props.dupe());
                props.insert(
                    Name::new(FlowSmolStr::new_inline("constructor")),
                    Property::new(PropertyInner::Method {
                        key_loc: None,
                        type_: void_returning(construct),
                        optional: false,
                        writable: false,
                    }),
                );
                cx.generate_property_map(props)
            }
            None => instance.inst.proto_props.dupe(),
        },
        ..(*instance.inst).clone()
    });
    Ok(Type::new(TypeInner::DefT(
        base_reason.dupe(),
        DefT::new(DefTInner::InstanceT(Rc::new(InstanceT::new(
            InstanceTInner {
                inst,
                static_: t.dupe(),
                super_: instance.super_.dupe(),
                implements: instance.implements.dupe(),
            },
        )))),
    )))
}

// The overloads among construct sigs that `n` type arguments can specialize:
// the ones whose type parameters accept that many, the way TypeScript picks the
// base constructors of `extends Base<...>`.
pub fn construct_ts_for_targs(ts: &[Type], n: usize) -> Vec<Type> {
    ts.iter()
        .flat_map(|t| match t.deref() {
            TypeInner::IntersectionT(_, rep) => rep.members_iter().duped().collect::<Vec<_>>(),
            _ => vec![t.dupe()],
        })
        .filter(|t| match t.deref() {
            TypeInner::DefT(_, def_t) => match def_t.deref() {
                DefTInner::PolyT(poly) => {
                    let required = poly
                        .tparams
                        .iter()
                        .filter(|tp| tp.default.is_none())
                        .count();
                    (required..=poly.tparams.len()).contains(&n)
                }
                DefTInner::FunT(..) => n == 0,
                _ => false,
            },
            _ => false,
        })
        .collect()
}

// Combine a list of construct sigs into the canonical overload form: a single
// funtype if there's only one, an [IntersectionT] of funtypes for two or more.
// This is the same shape [class_sig.rs] and [type_sig_merge.rs] produce for
// direct overloads, so [CallT] dispatch and structural subtyping get standard
// overload resolution for free.
//
// Members that are themselves [IntersectionT] are flattened: an interface's
// own slot already stores its overloads as an [IntersectionT], and an
// inherited slot does the same, so without flattening a child + inherited
// pair becomes [IntersectionT(IntersectionT(o0, o1), inh)] — a nesting
// [ty_normalizer]'s one-level [InterRep.members] unwrap doesn't handle.
pub fn combine_construct_ts(ts: Vec<Type>) -> Option<Type> {
    let flat: Vec<Type> = ts
        .into_iter()
        .flat_map(|t| match t.deref() {
            TypeInner::IntersectionT(_, rep) => rep.members_iter().duped().collect::<Vec<_>>(),
            _ => vec![t.dupe()],
        })
        .collect();
    let mut iter = flat.into_iter();
    let t0 = iter.next()?;
    match iter.next() {
        None => Some(t0),
        Some(t1) => {
            let rest: Vec<Type> = iter.collect();
            let reason = flow_typing_type::type_util::reason_of_t(&t0).dupe();
            Some(Type::new(TypeInner::IntersectionT(
                reason,
                inter_rep::make(t0, t1, rest.into()),
            )))
        }
    }
}

// The `constructor` method of an instance: a class keeps it on its prototype. An interface the
// object kit builds by slicing another type has no class id and folds every member it keeps,
// methods included, into its own props.
pub fn instance_constructor<'cx>(
    cx: &mut Context<'cx>,
    inst: &InstType,
) -> Option<flow_typing_type::type_::Property> {
    let name = Name::new(FlowSmolStr::new_inline("constructor"));
    cx.get_prop(inst.proto_props.dupe(), &name).or_else(|| {
        if inst.class_id == ALocId::none() {
            cx.get_prop(inst.own_props.dupe(), &name)
                .filter(flow_typing_type::type_::property::is_method)
        } else {
            None
        }
    })
}

// Extract a construct sig from a class [this] (the instance type wrapped by
// [ClassT]). Walks the class's super chain looking for "constructor" in
// [proto_props], then normalizes: unbinds `this` (a construct sig has no
// meaningful receiver — `new` produces a fresh instance) and sets [return_t]
// to the instance. We walk manually rather than reading the method with a
// [NoMethodAction] method call, because that returns an unresolved [OpenT] that
// [normalize_construct_sig] can't rewrite — by the time it resolves, subtyping
// has already seen the raw method-bound funtype.
pub fn extract_class_ctor_t<'cx>(
    concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
    cx: &mut Context<'cx>,
    this: &Type,
) -> Result<Option<Type>, FlowJsException> {
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::PolyTData;
    use flow_typing_type::type_::poly;
    fn lookup_ctor<'cx>(
        cx: &mut Context<'cx>,
        inst: &InstType,
        super_: &Type,
        chain: &Chain,
        recur: impl Fn(&mut Context<'cx>, &Type, Chain) -> Result<Option<Type>, FlowJsException>,
    ) -> Result<Option<Type>, FlowJsException> {
        match instance_constructor(cx, inst) {
            // A setter-only "constructor" is reachable: the parser emits
            // [ConstructorCannotBeAccessor] but still produces a [Method.Set] AST
            // node which lands in [s.setters] under "constructor", and the
            // default-ctor synthesizer's [Method] then loses to the setter in
            // [Class_sig.elements]'s left-biased [SMap.union]. Bail with [None]
            // rather than walking [super]: the user explicitly wrote
            // [set constructor], so silently inheriting a parent ctor would mask
            // the parse error and produce a misleading construct sig at
            // [new C(...)] sites.
            Some(p) => Ok(flow_typing_type::type_::property::read_t(&p)),
            // A chain that comes back to an instance it has passed is cyclic, and has no
            // constructor beyond the ones already passed.
            None => {
                let link = ChainLink::of_instance(inst);
                if chain.contains(&link) {
                    return Ok(None);
                }
                let mut chain = chain.dupe();
                chain.insert(link);
                recur(cx, super_, chain)
            }
        }
    }
    fn find_ctor<'cx>(
        concretize: &dyn Fn(&mut Context<'_>, &Type) -> Result<Vec<Type>, FlowJsException>,
        cx: &mut Context<'cx>,
        t: &Type,
        chain: Chain,
    ) -> Result<Option<Type>, FlowJsException> {
        for t in concretize(cx, t)? {
            let result = match t.deref() {
                TypeInner::DefT(_, def_t) if let DefTInner::InstanceT(inst_t) = def_t.deref() => {
                    lookup_ctor(cx, &inst_t.inst, &inst_t.super_, &chain, |cx, t, chain| {
                        find_ctor(concretize, cx, t, chain)
                    })?
                }
                TypeInner::ThisInstanceT(deref!(ThisInstanceTData { instance, .. })) => {
                    lookup_ctor(
                        cx,
                        &instance.inst,
                        &instance.super_,
                        &chain,
                        |cx, t, chain| find_ctor(concretize, cx, t, chain),
                    )?
                }
                TypeInner::DefT(_, def_t) if let DefTInner::ClassT(inner) = def_t.deref() => {
                    find_ctor(concretize, cx, inner, chain.dupe())?
                }
                // Preserve [PolyT] so generic classes carry their tparams through to
                // call sites. Without this, downstream sees unsubstituted [BoundT]
                // in argument/return positions. Fresh generated id — the wrapped
                // polytype is a different value from the class's [PolyT], so
                // memoization on the original id would be wrong.
                TypeInner::DefT(r, def_t)
                    if let DefTInner::PolyT(
                        deref!(PolyTData {
                            kind: poly_kind,
                            tparams_loc,
                            tparams,
                            t_out,
                            id: _,
                            strictness_kind,
                        }),
                    ) = def_t.deref() =>
                {
                    find_ctor(concretize, cx, t_out, chain.dupe())?.map(|ctor| {
                        Type::new(TypeInner::DefT(
                            r.dupe(),
                            DefT::new(DefTInner::PolyT(Box::new(PolyTData {
                                kind: *poly_kind,
                                tparams_loc: tparams_loc.dupe(),
                                tparams: tparams.dupe(),
                                t_out: ctor,
                                id: poly::Id::generate_id(),
                                strictness_kind: *strictness_kind,
                            }))),
                        ))
                    })
                }
                TypeInner::GenericT(deref!(GenericTData { bound, .. })) => {
                    find_ctor(concretize, cx, bound, chain.dupe())?
                }
                // The base of a class that extends an intersection: its parts are searched in
                // order, each from where the chain branches, as a lookup of the constructor does.
                TypeInner::IntersectionT(_, rep) => {
                    let mut ctor = None;
                    for member in rep.members_iter() {
                        ctor = find_ctor(concretize, cx, member, chain.dupe())?;
                        if ctor.is_some() {
                            break;
                        }
                    }
                    ctor
                }
                _ => None,
            };
            if let Some(ctor) = result {
                return Ok(Some(ctor));
            }
        }
        Ok(None)
    }
    Ok(find_ctor(concretize, cx, this, Chain::new())?
        .map(|ctor| flow_typing_type::type_util::normalize_construct_sig(Some(this.dupe()), ctor)))
}

pub fn collect_lowers<'cx>(
    filter_empty: bool,
    cx: &mut Context<'cx>,
    seen: &mut BTreeSet<i32>,
    acc: &mut Vec<Type>,
    ts: Vec<Type>,
) {
    let mut work_list = VecDeque::from(ts);
    while let Some(t) = work_list.pop_front() {
        match t.deref() {
            TypeInner::OpenT(tvar) => {
                let id = tvar.id() as i32;
                if seen.contains(&id) {
                    // already unwrapped, continue
                    continue;
                } else {
                    seen.insert(id);
                    work_list.push_front(cx.resolve_tvar(id));
                }
            }
            TypeInner::DefT(_, def_t) if filter_empty => {
                if matches!(def_t.deref(), DefTInner::EmptyT) {
                    continue;
                } else {
                    acc.push(t);
                }
            }
            _ => {
                acc.push(t);
            }
        }
    }
}

pub fn try_collect_lowers<'cx>(
    filter_empty: bool,
    cx: &mut Context<'cx>,
    seen: &mut BTreeSet<i32>,
    acc: &mut Vec<Type>,
    ts: Vec<Type>,
) -> Result<(), JobError> {
    let mut work_list = VecDeque::from(ts);
    while let Some(t) = work_list.pop_front() {
        match t.deref() {
            TypeInner::OpenT(tvar) => {
                let id = tvar.id() as i32;
                if seen.contains(&id) {
                    continue;
                } else {
                    seen.insert(id);
                    work_list.push_front(cx.try_resolve_tvar(id)?);
                }
            }
            TypeInner::DefT(_, def_t) if filter_empty => {
                if matches!(def_t.deref(), DefTInner::EmptyT) {
                    continue;
                } else {
                    acc.push(t);
                }
            }
            _ => {
                acc.push(t);
            }
        }
    }
    Ok(())
}

pub fn merge_tvar_opt<'cx>(cx: &mut Context<'cx>, id: i32) -> Option<Type> {
    let mut t = cx.resolve_tvar(id);
    if let TypeInner::OpenT(tvar) = t.deref() {
        let mut seen = BTreeSet::new();
        seen.insert(id);
        let mut next_id = tvar.id() as i32;
        loop {
            if !seen.insert(next_id) {
                return None;
            }
            t = cx.resolve_tvar(next_id);
            match t.deref() {
                TypeInner::OpenT(tvar) => next_id = tvar.id() as i32,
                _ => break,
            }
        }
    }
    Some(t)
}

pub fn merge_tvar<'cx, F>(cx: &mut Context<'cx>, no_lowers: F, reason: &Reason, id: i32) -> Type
where
    F: FnOnce(&mut Context, &Reason) -> Type,
{
    match merge_tvar_opt(cx, id) {
        Some(t) => t,
        None => no_lowers(cx, reason),
    }
}

/// Whether `t` can recurse into further types during inspection walks (`type_filter`, `disjoint`).
/// Leaves cannot cycle back to an enclosing `OpenT` or `NominalT`, so pushing a cycle-guard frame
/// onto `FlowJsEnv` for them is unnecessary.
#[inline]
pub fn is_recursive_inspection_target(t: &Type) -> bool {
    matches!(
        t.deref(),
        TypeInner::UnionT(..)
            | TypeInner::IntersectionT(..)
            | TypeInner::NominalT { .. }
            | TypeInner::EvalT { .. }
            | TypeInner::GenericT(..)
            | TypeInner::NamespaceT(..)
    ) || matches!(
        t.deref(),
        TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::PolyT(_))
    )
}

/// Resolves `OpenT` and `AnnotT` chains via [`Context::find_resolved_with`], pushing traversed
/// `OpenT` ids onto `env` via `StackEntry::Tvar` only when the resolved target can recurse
/// further. Returns `None` if an `OpenT` id is already active on `env` or repeats within the
/// chain, or `Some((resolved, Some(next_env)))` when `env` was extended (`None` when `env` is
/// unchanged).
pub fn find_resolved_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    t: &Type,
) -> Option<(Type, Option<FlowJsEnv>)> {
    let mut inline = [0i32; 8];
    let mut inline_len = 0usize;
    let mut overflow: Option<Vec<i32>> = None;
    let Ok(res) = Context::find_resolved_with(cx, t, true, |cx, tvar| {
        let id = tvar.id() as i32;
        if env.is_tvar_active(id) {
            return Ok::<_, std::convert::Infallible>(None);
        }
        if inline_len < inline.len() {
            inline[inline_len] = id;
            inline_len += 1;
        } else {
            overflow.get_or_insert_with(Vec::new).push(id);
        }
        Ok(Some(cx.resolve_tvar(id)))
    });
    let flow_typing_context::FindResolved::Type(resolved) = res else {
        return None;
    };
    if inline_len == 0 || !is_recursive_inspection_target(&resolved) {
        return Some((resolved, None));
    }
    let mut next_env = env.dupe();
    for &id in &inline[..inline_len] {
        next_env = next_env.push_tvar_unchecked(id);
    }
    if let Some(extra) = overflow {
        for id in extra {
            next_env = next_env.push_tvar_unchecked(id);
        }
    }
    Some((resolved, Some(next_env)))
}

pub mod invalid_cyclic_type_validation {
    use std::collections::BTreeSet;
    use std::ops::Deref;

    use dupe::Dupe;
    use flow_common::polarity::Polarity;
    use flow_common::reason::Reason;
    use flow_typing_context::Context;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::PolyTData;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeAppTData;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::constraint::Constraints;
    use flow_typing_visitors::type_visitor::TypeVisitor;
    use flow_typing_visitors::type_visitor::type_default;
    use flow_utils_concurrency::job_error::JobError;

    // `(seen_tvars, force_all, hit_eval_or_cycle)`.
    // `hit_eval_or_cycle` is set whenever this subtree touches an `EvalT`, a tvar already in `seen`,
    // or a tvar forced with a cyclic error, meaning the enclosing tvar cannot be cached in
    // `validated_cyclic_tvars`.
    type Acc = (BTreeSet<i32>, bool, bool);

    struct TvarForcingVisitor {
        err: Option<JobError>,
    }

    impl TypeVisitor<Acc> for TvarForcingVisitor {
        fn call_prop<'cx>(
            &mut self,
            _cx: &mut Context<'cx>,
            _pole: Polarity,
            acc: Acc,
            _id: i32,
        ) -> Acc {
            acc
        }

        fn props<'cx>(
            &mut self,
            _cx: &mut Context<'cx>,
            _pole: Polarity,
            acc: Acc,
            _props_id: flow_typing_type::type_::properties::Id,
        ) -> Acc {
            acc
        }

        fn exports<'cx>(
            &mut self,
            _cx: &mut Context<'cx>,
            _pole: Polarity,
            acc: Acc,
            _id: flow_typing_type::type_::exports::Id,
        ) -> Acc {
            acc
        }

        fn type_<'cx>(&mut self, cx: &mut Context<'cx>, pole: Polarity, acc: Acc, t: &Type) -> Acc {
            if self.err.is_some() {
                return acc;
            }
            match t.deref() {
                // A type application is looked into through what it applies. Its type arguments
                // are deferred.
                TypeInner::TypeAppT(deref!(TypeAppTData { type_, .. })) => {
                    self.type_(cx, pole, acc, type_)
                }
                TypeInner::ThisTypeAppT(..) => acc,
                TypeInner::ThisInstanceT(..) => acc,
                TypeInner::EvalT { id, .. } => {
                    let (seen, force_all, _) = acc;
                    let evaluated = cx.evaluated();
                    match evaluated.get(id) {
                        None => (seen, force_all, true),
                        Some(eval_t) => self.type_(cx, pole, (seen, force_all, true), eval_t),
                    }
                }
                TypeInner::DefT(_, def_t) => {
                    match def_t.deref() {
                        DefTInner::FunT(_, _)
                        | DefTInner::ArrT(_)
                        | DefTInner::InstanceT(_)
                        | DefTInner::ReactAbstractComponentT(_)
                        | DefTInner::RendersT(_, _)
                        | DefTInner::EnumValueT(_)
                        | DefTInner::EnumObjectT { .. } => acc,
                        DefTInner::ObjT(obj) => self.type_(cx, pole, acc, &obj.proto_t),
                        // Base types
                        DefTInner::NumGeneralT(_)
                        | DefTInner::StrGeneralT(_)
                        | DefTInner::BoolGeneralT
                        | DefTInner::BigIntGeneralT(_)
                        | DefTInner::EmptyT
                        | DefTInner::MixedT(_, _)
                        | DefTInner::NullT(_)
                        | DefTInner::VoidT(_)
                        | DefTInner::TsVoidT
                        | DefTInner::SymbolT
                        | DefTInner::UniqueSymbolT(_)
                        | DefTInner::SingletonStrT { .. }
                        | DefTInner::NumericStrKeyT(_)
                        | DefTInner::SingletonNumT { .. }
                        | DefTInner::SingletonBoolT { .. }
                        | DefTInner::SingletonBigIntT { .. }
                        | DefTInner::ClassT(_)
                        | DefTInner::TypeT(_, _) => type_default(self, cx, pole, acc, t),
                        // Type parameters, and their bounds, are deferred.
                        DefTInner::PolyT(deref!(PolyTData { t_out, .. })) => {
                            self.type_(cx, pole, acc, t_out)
                        }
                    }
                }
                TypeInner::GenericT(..) => acc,
                TypeInner::AnyT(_, _)
                | TypeInner::FunProtoT(_)
                | TypeInner::ObjProtoT(_)
                | TypeInner::NullProtoT(_)
                | TypeInner::TemplateLiteralT { .. }
                | TypeInner::StringMappingT { .. }
                | TypeInner::OpenT(_)
                | TypeInner::PlaceholderT(_)
                | TypeInner::IntersectionT(_, _)
                | TypeInner::UnionT(_, _)
                | TypeInner::KeysT(_, _)
                | TypeInner::AnnotT(_, _, _)
                | TypeInner::NominalT { .. }
                | TypeInner::NamespaceT(_) => type_default(self, cx, pole, acc, t),
            }
        }

        fn tvar<'cx>(
            &mut self,
            cx: &mut Context<'cx>,
            pole: Polarity,
            acc: Acc,
            _r: &Reason,
            id: u32,
        ) -> Acc {
            if self.err.is_some() {
                return acc;
            }
            let (mut seen, force_all, hit) = acc;
            let id = id as i32;
            if cx.is_validating_post_force_tvar(id) {
                if let Constraints::FullyResolved(s) = cx.find_constraints(id) {
                    let s = s.clone();
                    s.force_cyclic_error(cx, |cx, r| cx.on_cyclic_tvar_error(r.dupe()));
                }
                return (seen, force_all, true);
            }
            if cx.is_validated_cyclic_tvar(id) {
                return (seen, force_all, hit);
            }
            if seen.contains(&id) {
                return (seen, force_all, true);
            }
            if !(force_all || cx.delayed_forcing_tvars().contains(&id)) {
                return (seen, force_all, hit);
            }
            seen.insert(id);
            let (forced_t, cyclic_err, is_resolved) = match cx.find_constraints(id) {
                Constraints::FullyResolved(s) => {
                    let s = s.clone();
                    match cx.try_force_fully_resolved_tvar(&s) {
                        Ok(t) => (t, s.already_forced_with_cyclic_error(), false),
                        Err(e) => {
                            self.err = Some(e);
                            return (seen, force_all, true);
                        }
                    }
                }
                Constraints::Resolved(t) => (t.dupe(), false, true),
            };
            if !is_resolved && !cyclic_err && cx.is_validated_cyclic_tvar(id) {
                return (seen, force_all, hit);
            }
            let (seen, _, child_hit) = self.type_(cx, pole, (seen, true, false), &forced_t);
            let tvar_hit = child_hit || cyclic_err || is_resolved;
            if self.err.is_none() && !tvar_hit {
                cx.mark_validated_cyclic_tvar(id);
            }
            (seen, force_all, hit || tvar_hit)
        }
    }

    fn needs_cyclic_validation(t: &Type) -> bool {
        match t.deref() {
            TypeInner::ThisTypeAppT(..)
            | TypeInner::ThisInstanceT(..)
            | TypeInner::GenericT(..)
            | TypeInner::AnyT(_, _)
            | TypeInner::FunProtoT(_)
            | TypeInner::ObjProtoT(_)
            | TypeInner::NullProtoT(_) => false,
            TypeInner::DefT(_, def_t) => match def_t.deref() {
                DefTInner::FunT(_, _)
                | DefTInner::ArrT(_)
                | DefTInner::InstanceT(_)
                | DefTInner::ReactAbstractComponentT(_)
                | DefTInner::RendersT(_, _)
                | DefTInner::EnumValueT(_)
                | DefTInner::EnumObjectT { .. }
                | DefTInner::NumGeneralT(_)
                | DefTInner::StrGeneralT(_)
                | DefTInner::BoolGeneralT
                | DefTInner::BigIntGeneralT(_)
                | DefTInner::EmptyT
                | DefTInner::MixedT(_, _)
                | DefTInner::NullT(_)
                | DefTInner::VoidT(_)
                | DefTInner::TsVoidT
                | DefTInner::SymbolT
                | DefTInner::UniqueSymbolT(_)
                | DefTInner::SingletonStrT { .. }
                | DefTInner::NumericStrKeyT(_)
                | DefTInner::SingletonNumT { .. }
                | DefTInner::SingletonBoolT { .. }
                | DefTInner::SingletonBigIntT { .. } => false,
                DefTInner::ObjT(obj) => needs_cyclic_validation(&obj.proto_t),
                DefTInner::ClassT(inner) | DefTInner::TypeT(_, inner) => {
                    needs_cyclic_validation(inner)
                }
                DefTInner::PolyT(deref!(PolyTData { t_out, .. })) => needs_cyclic_validation(t_out),
            },
            _ => true,
        }
    }

    pub fn validate_type<'cx>(
        cx: &mut Context<'cx>,
        t: &Type,
        force_all: bool,
    ) -> Result<(), JobError> {
        if !needs_cyclic_validation(t) {
            return Ok(());
        }
        let mut visitor = TvarForcingVisitor { err: None };
        visitor.type_(
            cx,
            Polarity::Positive,
            (BTreeSet::new(), force_all, false),
            t,
        );
        match visitor.err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    pub fn validate_post_force_tvar<'cx>(
        cx: &mut Context<'cx>,
        id: i32,
        t: &Type,
    ) -> Result<(), JobError> {
        if !needs_cyclic_validation(t) {
            cx.mark_validated_cyclic_tvar(id);
            return Ok(());
        }
        cx.with_validating_post_force_tvar(id, |cx| {
            let mut visitor = TvarForcingVisitor { err: None };
            let (_, _, hit) =
                visitor.type_(cx, Polarity::Positive, (BTreeSet::new(), true, false), t);
            if let Some(e) = visitor.err {
                return Err(e);
            }
            if !hit {
                let is_cyclic = matches!(
                    cx.find_constraints(id),
                    Constraints::FullyResolved(s) if s.already_forced_with_cyclic_error()
                );
                if !is_cyclic {
                    cx.mark_validated_cyclic_tvar(id);
                }
            }
            Ok(())
        })
    }
}

/// Attaches `RTypeAlias(name, Some(name_loc), ...)` to `t`. When `t` is a lazy `OpenT`
/// (e.g. `type A = B`), deferring via `map_on_resolved_type` attaches the alias directly
/// to the resolved type instead of an `OpenT` shell that later unwrapping strips away.
pub fn with_type_alias_reason<'cx>(
    cx: &mut Context<'cx>,
    name: FlowSmolStr,
    name_loc: ALoc,
    force_post_component: bool,
    t: &Type,
) -> Type {
    let apply_reason = move |reason: Reason| {
        reason.update_desc(|desc| {
            Some(VirtualReasonDesc::RTypeAlias(Arc::new((
                name.dupe(),
                Some(name_loc.dupe()),
                desc.map(Arc::new),
            ))))
        })
    };
    match t.deref() {
        TypeInner::OpenT(tvar) => {
            let reason = apply_reason(tvar.reason().dupe());
            map_on_resolved_type(
                cx,
                reason,
                force_post_component,
                t.dupe(),
                move |cx, resolved| {
                    let resolved = if force_post_component {
                        unwrap_fully_resolved_open_t(cx, &resolved, false)?
                    } else {
                        resolved
                    };
                    if matches!(resolved.deref(), TypeInner::NominalT { .. }) {
                        Ok(resolved)
                    } else {
                        Ok(type_util::mod_reason_of_t(&apply_reason, &resolved))
                    }
                },
            )
        }
        _ => type_util::mod_reason_of_t(&apply_reason, t),
    }
}

pub fn unwrap_fully_resolved_open_t<'cx>(
    cx: &mut Context<'cx>,
    t: &Type,
    force_all: bool,
) -> Result<Type, JobError> {
    let unwrapped = match t.deref() {
        TypeInner::OpenT(tvar) => {
            let id = tvar.id() as i32;
            match cx.find_constraints(id) {
                Constraints::FullyResolved(s) => {
                    let s = s.clone();
                    cx.try_force_fully_resolved_tvar(&s)?
                }
                Constraints::Resolved(resolved_t) => resolved_t.dupe(),
            }
        }
        _ => t.dupe(),
    };
    invalid_cyclic_type_validation::validate_type(cx, &unwrapped, force_all)?;
    Ok(unwrapped)
}

/// The tvar is forced later, as a unit of checking of its own rather than a
/// continuation of whatever solve happens to force it, so `f` runs at
/// [`FlowJsEnv::entry`].
pub fn map_on_resolved_type<'cx, F>(
    cx: &mut Context<'cx>,
    reason_op: Reason,
    force_post_component: bool,
    l: Type,
    f: F,
) -> Type
where
    F: for<'a> FnOnce(&mut Context<'a>, Type) -> Result<Type, JobError> + 'static,
{
    flow_typing_tvar::mk_fully_resolved_lazy(
        cx,
        reason_op,
        force_post_component,
        move |cx: &mut Context<'_>| {
            cx.run_in_signature_tvar_env(|cx| {
                let l = if force_post_component {
                    l
                } else {
                    unwrap_fully_resolved_open_t(cx, &l, true)?
                };
                let result = f(cx, l)?;
                unwrap_fully_resolved_open_t(cx, &result, !force_post_component)
            })
        },
    )
}

// Type predicates

// some types need to be resolved before proceeding further
pub fn needs_resolution(t: &Type) -> bool {
    match t.deref() {
        TypeInner::OpenT(_) | TypeInner::UnionT(_, _) => true,
        TypeInner::AnnotT(_, _, _) => true,
        TypeInner::NominalT { nominal_type, .. } => {
            matches!(
                nominal_type.underlying_t,
                flow_typing_type::type_::nominal::UnderlyingT::CustomError(deref!(
                    flow_typing_type::type_::nominal::CustomErrorData { .. }
                ),)
            )
        }
        _ => false,
    }
}

pub fn is_generic(t: &Type) -> bool {
    matches!(t.deref(), TypeInner::GenericT(..))
}

pub fn is_object_prototype_method(name: &Name) -> bool {
    matches!(
        name.as_str_opt(),
        Some(
            "isPrototypeOf"
                | "hasOwnProperty"
                | "propertyIsEnumerable"
                | "toLocaleString"
                | "toString"
                | "valueOf"
        )
    )
}

/// Whether the builtin `Function` may declare `name`. Its symbol-keyed members, such as
/// `Symbol.hasInstance`, are whatever the library merges into it, so any symbol may be one.
pub fn is_function_prototype(name: &Name) -> bool {
    matches!(name, Name::Symbol(_))
        || matches!(
            name.as_str_opt(),
            Some(
                "apply"
                    | "bind"
                    | "call"
                    | "arguments"
                    | "caller"
                    | "length"
                    | "name"
                    | "prototype"
            )
        )
        || is_object_prototype_method(name)
}

// neither object prototype methods nor callable signatures should be
// implied by an object indexer type
pub fn is_dictionary_exempt(name: &Name) -> bool {
    is_object_prototype_method(name)
}

pub fn update_lit_type_from_annot<'cx>(cx: &mut Context<'cx>, env: &FlowJsEnv, t: &Type) {
    match t.deref() {
        TypeInner::DefT(r, def_t) => match def_t.deref() {
            DefTInner::SingletonStrT {
                from_annot: false, ..
            }
            | DefTInner::SingletonNumT {
                from_annot: false, ..
            }
            | DefTInner::SingletonBoolT {
                from_annot: false, ..
            }
            | DefTInner::SingletonBigIntT {
                from_annot: false, ..
            } => {
                env.record_primitive_literal_check(r.loc().dupe());
            }
            DefTInner::ArrT(arr)
                if cx.no_array_tuple_view()
                    && let flow_typing_type::type_::ArrType::ArrayAT(data) = arr.deref()
                    && data.tuple_view.is_some()
                    && data.literal.is_literal() =>
            {
                env.record_primitive_literal_check(r.loc().dupe());
            }
            _ => {}
        },
        TypeInner::TemplateLiteralT {
            reason,
            from_annot: false,
            ..
        } => {
            env.record_primitive_literal_check(reason.loc().dupe());
        }
        _ => {}
    }
}

pub fn is_date(t: &Type) -> bool {
    match t.deref() {
        TypeInner::DefT(_, def_t) => {
            if let DefTInner::InstanceT(inst_t) = def_t.deref() {
                !matches!(
                    inst_t.inst.inst_kind,
                    InstanceKind::InterfaceKind { inline: true, .. }
                ) && inst_t.inst.class_name.as_deref() == Some("Date")
            } else {
                false
            }
        }
        _ => false,
    }
}

pub fn function_like(t: &Type) -> bool {
    match t.deref() {
        TypeInner::DefT(_, def_t) => {
            matches!(def_t.deref(), DefTInner::ClassT(_) | DefTInner::FunT(_, _))
        }
        _ => false,
    }
}

pub fn object_like(t: &Type) -> bool {
    match t.deref() {
        TypeInner::DefT(_, def_t) => {
            matches!(def_t.deref(), DefTInner::ObjT(_) | DefTInner::InstanceT(_))
                || function_like(t)
        }
        TypeInner::ThisInstanceT(..) => true,
        TypeInner::ObjProtoT(_) => true,
        TypeInner::FunProtoT(_) => true,
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => true,
        _ => function_like(t),
    }
}

/// Whether subtyping checks a primitive against this type through its boxed wrapper.
pub fn accepts_primitive_wrapper(def: &DefTInner) -> bool {
    match def {
        DefTInner::InstanceT(inst) => {
            matches!(
                inst.inst.inst_kind,
                InstanceKind::InterfaceKind {
                    reject_primitives: false,
                    ..
                }
            ) && inst.inst.strictness_kind.is_typescript_loose()
        }
        DefTInner::ObjT(obj) => obj.strictness_kind.is_typescript_loose(),
        _ => false,
    }
}

/// The builtin instance used when an operation boxes a primitive.
pub fn primitive_wrapper(def: &DefTInner) -> Option<&'static str> {
    match def {
        DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. } => Some("String"),
        DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. } => Some("Number"),
        DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. } => Some("Boolean"),
        DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. } => Some("BigInt"),
        DefTInner::SymbolT | DefTInner::UniqueSymbolT(_) => Some("Symbol"),
        _ => None,
    }
}

pub fn is_union_resolvable(t: &Type) -> bool {
    matches!(t.deref(), TypeInner::EvalT { .. } | TypeInner::KeysT(_, _))
}

pub mod tvar_visitors {

    use std::collections::BTreeMap;
    use std::collections::BTreeSet;
    use std::ops::Deref;
    use std::rc::Rc;

    use dupe::Dupe;
    use flow_common::polarity::Polarity;
    use flow_data_structure_wrapper::int_map::IntHashSet;
    use flow_typing_context::Context;
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::NominalType;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::constraint::Constraints;
    use flow_typing_type::type_::nominal;
    use flow_typing_type::type_::properties;
    use flow_typing_type::type_util;
    use flow_typing_visitors::type_visitor::TypeVisitor;
    use flow_typing_visitors::type_visitor::def_type_default;
    use flow_typing_visitors::type_visitor::props_default;
    use flow_typing_visitors::type_visitor::type_default;

    enum TvarVisitorResult {
        EncounteredPlaceholderType,
    }

    /// The tvars, property maps, and polymorphic types already visited. Many properties can reach
    /// the same map or polymorphic type, such as in a mapped type.
    #[derive(Default)]
    struct Seen {
        tvars: IntHashSet<i32>,
        props: BTreeSet<properties::Id>,
        polys: BTreeSet<usize>,
        poly_keepalive: Vec<DefT>,
    }

    fn def_type_once<'cx, V: TypeVisitor<Result<Seen, TvarVisitorResult>>>(
        visitor: &mut V,
        cx: &mut Context<'cx>,
        pole: Polarity,
        acc: Result<Seen, TvarVisitorResult>,
        def_t: &DefT,
    ) -> Result<Seen, TvarVisitorResult> {
        if matches!(def_t.deref(), DefTInner::PolyT(_)) {
            let mut seen = acc?;
            if !seen.polys.insert(def_t.as_ptr() as usize) {
                return Ok(seen);
            }
            seen.poly_keepalive.push(def_t.dupe());
            return def_type_default(visitor, cx, pole, Ok(seen), def_t);
        }
        def_type_default(visitor, cx, pole, acc, def_t)
    }

    struct HasPlaceholdersVisitor {
        /// Whether only the placeholders for reached type parameters count.
        reached_only: bool,
        /// Whether the walk encountered a `Constraints::Resolved` tvar (which may still be
        /// under construction and therefore hide placeholders from maps that reach it).
        visited_resolved_tvar: bool,
        /// Whether the walk hit an already-seen property map (which may still be on the active
        /// stack and therefore not yet proven placeholder-free).
        reached_seen_props: bool,
        /// Stuck evaluations and composite bounds can share nominal types along many
        /// paths. Allocate the memo only for those walks, outside the by-value `Seen`.
        seen_nominals: Option<Box<(BTreeMap<usize, bool>, Vec<Rc<NominalType>>)>>,
    }

    impl HasPlaceholdersVisitor {
        #[cold]
        #[inline(never)]
        fn visit_nominal_once<'cx>(
            &mut self,
            cx: &mut Context<'cx>,
            pole: Polarity,
            seen: Seen,
            t: &Type,
            nominal_type: &Rc<NominalType>,
        ) -> Result<Seen, TvarVisitorResult> {
            let running_eval_id = match &nominal_type.nominal_id {
                nominal::Id::StuckEval(nominal::StuckEvalKind::StuckEvalForRunningEvaluation(
                    ev,
                )) => Some(ev.0.dupe()),
                _ => None,
            };
            let is_running = running_eval_id.is_some();
            if is_running {
                self.visited_resolved_tvar = true;
            }
            let ptr = Rc::as_ptr(nominal_type) as usize;
            let cache = self.seen_nominals.get_or_insert_with(Default::default);
            if let Some(&clean) = cache.0.get(&ptr) {
                if !clean {
                    self.reached_seen_props = true;
                }
                return Ok(seen);
            }
            cache.0.insert(ptr, false);
            cache.1.push(nominal_type.dupe());
            let prev_seen_props = std::mem::replace(&mut self.reached_seen_props, false);
            let prev_resolved_tvar = std::mem::replace(&mut self.visited_resolved_tvar, false);
            let mut res = type_default(self, cx, pole, Ok(seen), t);
            if let Some(ev_id) = running_eval_id
                && let Some(ev) = cx.get_evaluated(&ev_id)
                && !matches!(
                    ev.deref(),
                    TypeInner::NominalT { nominal_type: nt, .. }
                        if matches!(
                            nt.nominal_id,
                            nominal::Id::StuckEval(
                                nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_)
                            )
                        )
                )
            {
                res = self.type_(cx, pole, res, &ev);
            }
            let clean = !is_running && !self.reached_seen_props && !self.visited_resolved_tvar;
            self.reached_seen_props |= prev_seen_props;
            self.visited_resolved_tvar |= prev_resolved_tvar;
            if let Some(cache) = self.seen_nominals.as_mut() {
                cache.0.insert(ptr, clean);
            }
            res
        }
        fn constraint_node<'cx>(
            &mut self,
            cx: &mut Context<'cx>,
            pole: Polarity,
            acc: Result<Seen, TvarVisitorResult>,
            id: i32,
        ) -> Result<Seen, TvarVisitorResult> {
            let mut seen = acc?;
            match cx.find_constraints(id) {
                Constraints::FullyResolved(_) => Ok(seen),
                Constraints::Resolved(t) => {
                    self.visited_resolved_tvar = true;
                    if !seen.tvars.insert(id) {
                        return Ok(seen);
                    }
                    let t = t.dupe();
                    self.type_(cx, pole, Ok(seen), &t)
                }
            }
        }
    }

    impl TypeVisitor<Result<Seen, TvarVisitorResult>> for HasPlaceholdersVisitor {
        fn type_<'cx>(
            &mut self,
            cx: &mut Context<'cx>,
            pole: Polarity,
            acc: Result<Seen, TvarVisitorResult>,
            t: &Type,
        ) -> Result<Seen, TvarVisitorResult> {
            if type_util::is_atomic_leaf_type(t) {
                return acc;
            }
            let seen = acc?;
            match t.deref() {
                TypeInner::PlaceholderT(data) if !self.reached_only || data.reached => {
                    Err(TvarVisitorResult::EncounteredPlaceholderType)
                }
                TypeInner::PlaceholderT(_) => Ok(seen),
                TypeInner::OpenT(tvar) => {
                    self.constraint_node(cx, pole, Ok(seen), tvar.id() as i32)
                }
                TypeInner::NominalT { nominal_type, .. }
                    if matches!(nominal_type.nominal_id, nominal::Id::StuckEval(_))
                        || matches!(
                            nominal_type.upper_t.as_deref(),
                            Some(TypeInner::UnionT(..) | TypeInner::IntersectionT(..))
                        ) =>
                {
                    self.visit_nominal_once(cx, pole, seen, t, nominal_type)
                }
                _ => type_default(self, cx, pole, Ok(seen), t),
            }
        }

        fn tvar<'cx>(
            &mut self,
            cx: &mut Context<'cx>,
            pole: Polarity,
            acc: Result<Seen, TvarVisitorResult>,
            _r: &flow_common::reason::Reason,
            id: u32,
        ) -> Result<Seen, TvarVisitorResult> {
            self.constraint_node(cx, pole, acc, id as i32)
        }

        fn props<'cx>(
            &mut self,
            cx: &mut Context<'cx>,
            pole: Polarity,
            acc: Result<Seen, TvarVisitorResult>,
            props_id: properties::Id,
        ) -> Result<Seen, TvarVisitorResult> {
            let mut seen = acc?;
            if cx.is_property_map_fully_resolved(&props_id) {
                return Ok(seen);
            }
            if !seen.props.insert(props_id.dupe()) {
                self.reached_seen_props = true;
                return Ok(seen);
            }
            let prev_seen_props = std::mem::replace(&mut self.reached_seen_props, false);
            let prev_resolved_tvar = std::mem::replace(&mut self.visited_resolved_tvar, false);
            // A lazy map has placeholders only where its source or the substituted types do.
            let res = match cx.lazy_property_map_parts(&props_id) {
                Some((source, targs)) => targs
                    .iter()
                    .fold(self.props(cx, pole, Ok(seen), source), |acc, t| {
                        self.type_(cx, pole, acc, t)
                    }),
                None => props_default(self, cx, pole, Ok(seen), props_id.dupe()),
            };
            let clean = !self.reached_seen_props && !self.visited_resolved_tvar;
            self.reached_seen_props |= prev_seen_props;
            self.visited_resolved_tvar |= prev_resolved_tvar;
            if !self.reached_only && res.is_ok() && clean {
                cx.mark_property_map_fully_resolved(props_id);
            }
            res
        }

        fn def_type<'cx>(
            &mut self,
            cx: &mut Context<'cx>,
            pole: Polarity,
            acc: Result<Seen, TvarVisitorResult>,
            def_t: &DefT,
        ) -> Result<Seen, TvarVisitorResult> {
            def_type_once(self, cx, pole, acc, def_t)
        }

        fn instance_type<'cx>(
            &mut self,
            cx: &mut Context<'cx>,
            pole: Polarity,
            acc: Result<Seen, TvarVisitorResult>,
            inst: &flow_typing_type::type_::InstanceT,
        ) -> Result<Seen, TvarVisitorResult> {
            if matches!(
                inst.inst.inst_kind,
                flow_typing_type::type_::InstanceKind::InterfaceKind { inline: true, .. }
            ) && inst.inst.class_name.as_deref() == Some("ThisType")
            {
                return acc;
            }
            flow_typing_visitors::type_visitor::instance_type_default(self, cx, pole, acc, inst)
        }
    }

    pub fn has_placeholders(cx: &mut Context<'_>, t: &Type) -> bool {
        if type_util::is_atomic_leaf_type(t) {
            return false;
        }
        if let TypeInner::OpenT(tvar) = t.deref()
            && matches!(
                cx.find_constraints(tvar.id() as i32),
                Constraints::FullyResolved(_)
            )
        {
            return false;
        }
        let mut visitor = HasPlaceholdersVisitor {
            reached_only: false,
            visited_resolved_tvar: false,
            reached_seen_props: false,
            seen_nominals: None,
        };
        match visitor.type_(cx, Polarity::Positive, Ok(Seen::default()), t) {
            Err(TvarVisitorResult::EncounteredPlaceholderType) => true,
            Ok(seen) => {
                if !visitor.visited_resolved_tvar {
                    for props_id in seen.props {
                        cx.mark_property_map_fully_resolved(props_id);
                    }
                }
                false
            }
        }
    }

    pub fn replace_placeholders<'cx>(
        cx: &mut Context<'cx>,
        t: Type,
        target_loc: Option<&flow_aloc::ALoc>,
        replacement: &Type,
    ) -> Type {
        use flow_common::reason::Reason;
        use flow_typing_type::type_::eval;
        use flow_typing_type::type_::exports;
        use flow_typing_type::type_::properties;
        use flow_typing_visitors::type_mapper::TypeMapper;
        struct PlaceholderReplacer<'a> {
            target_loc: Option<&'a flow_aloc::ALoc>,
            replacement: &'a Type,
            seen_tvars: std::collections::BTreeSet<i32>,
        }
        impl<'cx> TypeMapper<'cx, ()> for PlaceholderReplacer<'_> {
            fn tvar(&mut self, _cx: &mut Context<'cx>, _map_cx: &(), _r: &Reason, id: u32) -> u32 {
                id
            }

            fn call_prop(&mut self, _cx: &mut Context<'cx>, _map_cx: &(), id: i32) -> i32 {
                id
            }

            fn props(
                &mut self,
                cx: &mut Context<'cx>,
                map_cx: &(),
                id: properties::Id,
            ) -> properties::Id {
                let pmap = cx.find_props(id.dupe());
                let mut changed = false;
                let mut new_map = BTreeMap::new();
                for (name, prop) in pmap.iter() {
                    let prop_prime = flow_typing_visitors::type_mapper::prop_default(
                        self,
                        cx,
                        map_cx,
                        prop.dupe(),
                    );
                    if prop_prime != *prop {
                        changed = true;
                    }
                    new_map.insert(name.dupe(), prop_prime);
                }
                if changed {
                    cx.generate_property_map(properties::PropertiesMap::from_btree_map(new_map))
                } else {
                    id
                }
            }

            fn exports(
                &mut self,
                _cx: &mut Context<'cx>,
                _map_cx: &(),
                id: exports::Id,
            ) -> exports::Id {
                id
            }

            fn eval_id(&mut self, _cx: &mut Context<'cx>, _map_cx: &(), _id: eval::Id) -> eval::Id {
                eval::Id::generate_id()
            }

            fn type_(&mut self, cx: &mut Context<'cx>, map_cx: &(), t: Type) -> Type {
                match t.deref() {
                    TypeInner::PlaceholderT(data) => {
                        if self.target_loc.is_none_or(|loc| data.reason.loc() == loc) {
                            self.replacement.dupe()
                        } else {
                            flow_typing_type::type_::mixed_t::at(data.reason.loc().dupe())
                        }
                    }
                    TypeInner::OpenT(tvar) => {
                        let id = tvar.id() as i32;
                        if !self.seen_tvars.insert(id) {
                            return t;
                        }
                        let inner_opt = match cx.find_constraints(id) {
                            flow_typing_type::type_::constraint::Constraints::Resolved(inner) => {
                                Some(inner.dupe())
                            }
                            flow_typing_type::type_::constraint::Constraints::FullyResolved(
                                state,
                            ) => {
                                let state = state.clone();
                                Some(cx.force_fully_resolved_tvar(&state))
                            }
                        };
                        let result = if let Some(inner) = inner_opt {
                            let mapped = self.type_(cx, map_cx, inner.dupe());
                            if mapped == inner { t } else { mapped }
                        } else {
                            t
                        };
                        self.seen_tvars.remove(&id);
                        result
                    }
                    _ => flow_typing_visitors::type_mapper::type_default(self, cx, map_cx, t),
                }
            }
        }
        let mut replacer = PlaceholderReplacer {
            target_loc,
            replacement,
            seen_tvars: std::collections::BTreeSet::new(),
        };
        replacer.type_(cx, &(), t)
    }

    /// Whether `t` has a placeholder for a reached type parameter (see
    /// `PlaceholderTData::reached`).
    pub fn has_reached_placeholders(cx: &mut Context<'_>, t: &Type) -> bool {
        if type_util::is_atomic_leaf_type(t) {
            return false;
        }
        if let TypeInner::OpenT(tvar) = t.deref()
            && matches!(
                cx.find_constraints(tvar.id() as i32),
                Constraints::FullyResolved(_)
            )
        {
            return false;
        }
        let mut visitor = HasPlaceholdersVisitor {
            reached_only: true,
            visited_resolved_tvar: false,
            reached_seen_props: false,
            seen_nominals: None,
        };
        match visitor.type_(cx, Polarity::Positive, Ok(Seen::default()), t) {
            Err(TvarVisitorResult::EncounteredPlaceholderType) => true,
            Ok(_) => false,
        }
    }
}

// Errors

pub fn error_message_kind_of_lower(
    t: &Type,
) -> Option<flow_typing_errors::error_message::LowerKind> {
    use flow_typing_errors::error_message::LowerKind;
    match t.deref() {
        TypeInner::DefT(_, def_t) => match def_t.deref() {
            DefTInner::NullT(_) => Some(LowerKind::PossiblyNull),
            DefTInner::VoidT(_) | DefTInner::TsVoidT => Some(LowerKind::PossiblyVoid),
            _ => None,
        },
        _ => None,
    }
}

/// What a property read ([GetPropTData]) that does not apply to a type is reported as.
pub fn incompatible_get_prop<CX: ContextFamily>(
    data: &GetPropTData<CX>,
) -> IncompatibleUpperData<ALoc> {
    use flow_typing_errors::error_message::UpperKind;
    use flow_typing_type::type_::PropRef;
    use flow_typing_type::type_::name_of_propref;

    let kind = match data.propref.as_ref() {
        PropRef::Named { reason, .. } | PropRef::Constructor(reason) => {
            UpperKind::IncompatibleGetPropT(reason.loc().dupe(), name_of_propref(&data.propref))
        }
        PropRef::Computed { reason, .. } => {
            UpperKind::IncompatibleGetPropT(reason.loc().dupe(), None)
        }
    };
    IncompatibleUpperData {
        loc: data.reason.loc().dupe(),
        kind,
    }
}

/// What a method call ([MethodTData]) that does not apply to a type is reported as.
pub fn incompatible_method<CX: ContextFamily>(
    data: &MethodTData<CX>,
) -> IncompatibleUpperData<ALoc> {
    use flow_typing_errors::error_message::UpperKind;
    use flow_typing_type::type_::PropRef;
    use flow_typing_type::type_::name_of_propref;

    let kind = match data.propref.as_ref() {
        PropRef::Named { reason, .. } | PropRef::Constructor(reason) => {
            UpperKind::IncompatibleMethodT(reason.loc().dupe(), name_of_propref(&data.propref))
        }
        PropRef::Computed { reason, .. } => {
            UpperKind::IncompatibleMethodT(reason.loc().dupe(), None)
        }
    };
    IncompatibleUpperData {
        loc: data.reason.loc().dupe(),
        kind,
    }
}

/// What a specialization ([Specialization]) that does not apply to a type is reported as: a
/// specialization for an `extends` clause as one of a super class.
pub fn incompatible_specialization(spec: &Specialization) -> IncompatibleUpperData<ALoc> {
    use flow_typing_errors::error_message::UpperKind;
    use flow_typing_type::type_::VirtualRootUseOp;
    use flow_typing_type::type_::VirtualUseOpInner;

    let kind = if matches!(
        spec.use_op.deref(),
        VirtualUseOpInner::Op(VirtualRootUseOp::ClassExtendsCheck(..))
    ) {
        UpperKind::IncompatibleSuperT
    } else {
        UpperKind::IncompatibleSpecializeT
    };
    IncompatibleUpperData {
        loc: spec.reason2.loc().dupe(),
        kind,
    }
}

pub fn primary_reason_of_use_op(use_op: &UseOp) -> Option<Reason> {
    use dupe::OptionDupedExt;
    use flow_common::reason::mk_reason;
    use flow_typing_type::type_::AssignVarInit;
    use flow_typing_type::type_::AssignVarTarget;
    use flow_typing_type::type_::InitFieldData;
    use flow_typing_type::type_::JSXCreateElementData;
    use flow_typing_type::type_::RootUseOp;
    use flow_typing_type::type_::TypeApplicationTarget;
    use flow_typing_type::type_::TypeofApplicationData;
    use flow_typing_type::type_::ValueReference;
    use flow_typing_type::type_::ValueTypeReferenceData;
    use flow_typing_type::type_::root_of_use_op;

    let reason = match root_of_use_op(use_op) {
        RootUseOp::FunReturnStatement { value }
        | RootUseOp::GeneratorYield { value }
        | RootUseOp::ObjectSpread { op: value }
        | RootUseOp::ReactGetIntrinsic { literal: value }
        | RootUseOp::GetExport(value)
        | RootUseOp::GetProperty(value) => match value {
            ValueReference::Expression(expression) => {
                return Some(mk_reason(None, expression.loc.dupe()));
            }
            ValueReference::Type(
                deref!(ValueTypeReferenceData {
                    type_desc: TypeOrTypeDescT::Type(t),
                    ..
                }),
            ) => Some(reason_of_t(t)),
            ValueReference::Type(
                deref!(ValueTypeReferenceData {
                    type_desc: TypeOrTypeDescT::TypeDesc(_),
                    ..
                }),
            ) => None,
        },
        RootUseOp::ObjectRest(data) => {
            return Some(mk_reason(None, data.op_loc.dupe()));
        }
        RootUseOp::ObjectAddComputedProperty { op }
        | RootUseOp::ObjectChain { op }
        | RootUseOp::DeclareComponentRef { op }
        | RootUseOp::InitField(deref!(InitFieldData { op, .. }))
        | RootUseOp::TypeApplication {
            type_:
                TypeApplicationTarget::Reason(op)
                | TypeApplicationTarget::Typeof(deref!(TypeofApplicationData { reason: op, .. })),
        }
        | RootUseOp::RenderTypeInstantiation { render_type: op } => Some(op),
        RootUseOp::JSXCreateElement(deref!(JSXCreateElementData { op, .. })) => Some(op),
        RootUseOp::AssignVar { var, init } => match var.as_deref() {
            Some(AssignVarTarget::Variable(reason) | AssignVarTarget::Pattern { reason, .. }) => {
                Some(reason)
            }
            Some(AssignVarTarget::Annotation(TypeOrTypeDescT::Type(t))) => Some(reason_of_t(t)),
            Some(AssignVarTarget::Annotation(TypeOrTypeDescT::TypeDesc(_))) => None,
            None => match init {
                AssignVarInit::Expression(expression) => {
                    return Some(mk_reason(None, expression.loc.dupe()));
                }
                AssignVarInit::Type(
                    deref!(ValueTypeReferenceData {
                        type_desc: TypeOrTypeDescT::Type(t),
                        ..
                    }),
                ) => Some(reason_of_t(t)),
                AssignVarInit::Type(
                    deref!(ValueTypeReferenceData {
                        type_desc: TypeOrTypeDescT::TypeDesc(_),
                        ..
                    }),
                ) => None,
            },
        },
        RootUseOp::Cast {
            upper: deref!(upper),
            ..
        }
        | RootUseOp::ComponentRestParamCompatibility(
            deref!(ComponentRestParamCompatibilityData {
                rest_param: upper,
                ..
            }),
        )
        | RootUseOp::ClassExtendsCheck(deref!(ClassExtendsCheckData { extends: upper, .. }))
        | RootUseOp::ClassImplementsCheck(
            deref!(ClassImplementsCheckData {
                implements: upper,
                ..
            }),
        )
        | RootUseOp::EvalMappedType(
            deref!(EvalMappedTypeData {
                mapped_type: upper,
                ..
            }),
        ) => match upper {
            TypeOrTypeDescT::Type(t) => Some(reason_of_t(t)),
            TypeOrTypeDescT::TypeDesc(_) => None,
        },
        RootUseOp::ClassOwnProtoCheck(_) => None,
        RootUseOp::MakeReadOnly { .. } => None,
        RootUseOp::ClassMethodDefinition(data) => {
            return Some(mk_reason(None, data.class_loc.dupe()));
        }
        RootUseOp::Coercion(data) => return Some(mk_reason(None, data.target.dupe())),
        RootUseOp::ConformToCommonInterface(_) => None,
        RootUseOp::MergedDeclaration(deref!(MergedDeclarationData { current_decl, .. })) => {
            Some(current_decl)
        }
        RootUseOp::DeleteProperty(data) => return Some(mk_reason(None, data.prop.loc.dupe())),
        RootUseOp::DeleteVar { var } => return Some(mk_reason(None, var.loc.dupe())),
        RootUseOp::FunCall(data) => Some(&data.op),
        RootUseOp::FunCallMethod(data) => Some(&data.op),
        RootUseOp::FunImplicitReturn(data) => Some(&data.upper),
        RootUseOp::IndexedTypeAccess(data) => match &data.index {
            TypeOrTypeDescT::Type(t) => Some(reason_of_t(t)),
            TypeOrTypeDescT::TypeDesc(_) => None,
        },
        RootUseOp::TypeGuardIncompatibility(data) => match &data.guard_type {
            TypeOrTypeDescT::Type(t) => Some(reason_of_t(t)),
            TypeOrTypeDescT::TypeDesc(_) => None,
        },
        RootUseOp::InferBoundCompatibilityCheck { infer, .. } => {
            return Some(mk_reason(None, infer.loc.dupe()));
        }
        RootUseOp::ReactCreateElementCall(data) => Some(&data.op),
        RootUseOp::RecordCreate(data) => Some(&data.op),
        RootUseOp::Speculation(use_op) => return primary_reason_of_use_op(use_op),
        RootUseOp::SetProperty(data) => return Some(mk_reason(None, data.prop.loc.dupe())),
        RootUseOp::UpdateProperty(data) => return Some(mk_reason(None, data.prop.loc.dupe())),
        RootUseOp::SwitchRefinementCheck(_) => None,
        RootUseOp::PositiveTypeGuardConsistency(data) => Some(&data.reason),
        RootUseOp::AssertionFunctionConsistency(data) => Some(&data.exit_reason),
        RootUseOp::ArraySpread(loc) => return Some(mk_reason(None, loc.as_ref().dupe())),
        RootUseOp::GeneratorReturn(loc) => return Some(mk_reason(None, loc.as_ref().dupe())),
        RootUseOp::ConditionalType(loc) => return Some(mk_reason(None, loc.as_ref().dupe())),
        RootUseOp::OpaqueTypeBound(deref!((lower_loc, _))) => {
            return Some(mk_reason(None, lower_loc.dupe()));
        }
        RootUseOp::TypeParamDefault(deref!((default_loc, _))) => {
            return Some(mk_reason(None, default_loc.dupe()));
        }
        RootUseOp::ForOf(loc) => return Some(mk_reason(None, loc.as_ref().dupe())),
        RootUseOp::UnknownUse => None,
    };
    reason.duped()
}

pub fn use_op_of_lookup_action(action: &flow_typing_type::type_::LookupAction) -> UseOp {
    use flow_typing_type::type_::LookupAction;
    use flow_typing_type::type_::LookupActionMatchPropData;
    use flow_typing_type::type_::LookupPropsForSubtypingData;
    use flow_typing_type::type_::ReadPropData;
    use flow_typing_type::type_::WritePropData;
    match action {
        LookupAction::ReadProp(deref!(ReadPropData { use_op, .. }))
        | LookupAction::WriteProp(deref!(WritePropData { use_op, .. }))
        | LookupAction::LookupPropsForSubtyping(
            deref!(LookupPropsForSubtypingData { use_op, .. }),
        )
        | LookupAction::SuperProp(deref!((use_op, _, _, _)))
        | LookupAction::MatchProp(deref!(LookupActionMatchPropData { use_op, .. })) => {
            use_op.dupe()
        }
    }
}

// Errors

#[derive(Debug, Clone)]
pub struct SpeculativeError(pub Box<ErrorMessage<ALoc>>);

impl From<SpeculativeError> for FlowJsException {
    fn from(e: SpeculativeError) -> Self {
        FlowJsException::Speculative(e)
    }
}

impl From<flow_utils_concurrency::worker_cancel::WorkerCanceled> for FlowJsException {
    fn from(e: flow_utils_concurrency::worker_cancel::WorkerCanceled) -> Self {
        FlowJsException::WorkerCanceled(e)
    }
}

impl From<flow_utils_concurrency::job_error::CheckTimeout> for FlowJsException {
    fn from(e: flow_utils_concurrency::job_error::CheckTimeout) -> Self {
        FlowJsException::TimedOut(e)
    }
}

impl From<JobError> for FlowJsException {
    fn from(e: JobError) -> Self {
        match e {
            JobError::Canceled(c) => FlowJsException::WorkerCanceled(c),
            JobError::TimedOut(t) => FlowJsException::TimedOut(t),
            JobError::DebugThrow { loc } => FlowJsException::DebugThrow { loc },
        }
    }
}

#[derive(Debug, Clone)]
pub enum FlowJsException {
    Speculative(SpeculativeError),
    SpeculationSingletonError,
    LimitExceeded,
    WorkerCanceled(flow_utils_concurrency::worker_cancel::WorkerCanceled),
    TimedOut(flow_utils_concurrency::job_error::CheckTimeout),
    DebugThrow { loc: ALoc },
}

pub fn flow_js_result_to_job_error<T>(result: Result<T, FlowJsException>) -> Result<T, JobError> {
    match result {
        Ok(value) => Ok(value),
        Err(FlowJsException::WorkerCanceled(c)) => Err(JobError::Canceled(c)),
        Err(FlowJsException::TimedOut(t)) => Err(JobError::TimedOut(t)),
        Err(FlowJsException::DebugThrow { loc }) => Err(JobError::DebugThrow { loc }),
        Err(err) => panic!("Non speculating: {:?}", err),
    }
}

// When emitting a single error for a representative union member, wrap the
// [use_op] with a [UnionRepresentative] frame so the error says "at least one
// member of …".  Skip the frame when [representative] itself resolves to a
// union, because the recursive flow will add its own frame.
pub fn union_representative_use_op(
    cx: &mut Context,
    l: &Type,
    representative: &Type,
    use_op: UseOp,
) -> UseOp {
    use flow_typing_type::type_::UnionRepresentativeData;
    use flow_typing_type::type_::VirtualFrameUseOp;
    use flow_typing_type::type_::VirtualUseOp;
    use flow_typing_type::type_util;

    if matches!(&*cx.find_resolved(representative), TypeInner::UnionT(_, _)) {
        use_op
    } else {
        VirtualUseOp::frame(
            VirtualFrameUseOp::UnionRepresentative(Box::new(UnionRepresentativeData {
                loc: type_util::loc_of_t(l).dupe(),
                reference_loc: type_util::loc_of_t(l).dupe(),
                union: type_or_type_desc_for_error(l),
            })),
            use_op,
        )
    }
}

/// Keeps a type for post-inference normalization.
pub fn type_or_type_desc_for_error(t: &Type) -> TypeOrTypeDescT {
    TypeOrTypeDescT::Type(t.dupe())
}

/// Retains a type for error normalization alongside its stable rendered reference.
pub fn type_reference_for_error(t: &Type) -> ErrorTypeReferenceData<ALoc> {
    use flow_typing_type::type_util;

    let reason = type_util::reason_of_t(t);
    ErrorTypeReferenceData {
        loc: reason.loc().dupe(),
        reference_loc: type_util::loc_of_t(t).dupe(),
        type_desc: type_or_type_desc_for_error(t),
    }
}

/// Keeps a type for post-inference normalization at a caller-selected primary location.
pub fn type_reference_at_loc_for_error(t: &Type, loc: ALoc) -> ErrorTypeReferenceData<ALoc> {
    use flow_typing_type::type_util;

    ErrorTypeReferenceData {
        loc,
        reference_loc: type_util::loc_of_t(t).dupe(),
        type_desc: type_or_type_desc_for_error(t),
    }
}

/// Extracts a user-written name for error messages without retaining its reason.
pub fn description_name_for_error(reason: &Reason) -> Option<FlowSmolStr> {
    match reason.desc(false) {
        Some(VirtualReasonDesc::RIdentifier(name) | VirtualReasonDesc::RType(name)) => {
            Some(name.dupe())
        }
        _ => None,
    }
}

/// Captures the source-level construct used as a type without retaining its reason.
pub fn value_as_type_reference_for_error(reason: &Reason) -> Option<ValueAsTypeReference> {
    match reason.desc(false) {
        Some(VirtualReasonDesc::RIdentifier(name) | VirtualReasonDesc::RType(name)) => {
            Some(ValueAsTypeReference::Name(name.dupe()))
        }
        _ => None,
    }
}

/// Captures the semantic description and location of a type guard without retaining its reason.
pub fn type_guard_reference_for_error(type_guard: &TypeGuard) -> TypeGuardReferenceData<ALoc> {
    let TypeGuardInner {
        reason,
        inferred,
        param_name: (param_loc, param_name),
        ..
    } = type_guard.deref();
    // An inferred type guard is described by the parameter it refines.
    if *inferred {
        return TypeGuardReferenceData {
            loc: param_loc.dupe(),
            kind: TypeGuardReferenceKind::Parameter(Some(param_name.dupe())),
        };
    }
    let kind = match reason.desc(false) {
        Some(VirtualReasonDesc::RIdentifier(name)) => {
            TypeGuardReferenceKind::Parameter(Some(name.dupe()))
        }
        _ => TypeGuardReferenceKind::TypeGuard,
    };
    TypeGuardReferenceData {
        loc: reason.loc().dupe(),
        kind,
    }
}

pub fn expression_reference_kind_for_error<M: Dupe, T: Dupe>(
    expression: &ast::expression::Expression<M, T>,
) -> ExpressionReferenceKind {
    use ast::expression::ExpressionInner;

    match expression.deref() {
        ExpressionInner::TypeCast { inner, .. } => {
            expression_reference_kind_for_error(&inner.expression)
        }
        ExpressionInner::Object { .. } => ExpressionReferenceKind::ObjectLiteral,
        ExpressionInner::Array { .. } => ExpressionReferenceKind::ArrayLiteral,
        ExpressionInner::ArrowFunction { inner, .. } => {
            let kind = if inner.async_ {
                ExpressionFunctionKind::Async
            } else {
                ExpressionFunctionKind::Normal
            };
            ExpressionReferenceKind::Function(kind)
        }
        ExpressionInner::Function { inner, .. } => {
            let kind = match (inner.async_, inner.generator) {
                (false, false) => ExpressionFunctionKind::Normal,
                (true, false) => ExpressionFunctionKind::Async,
                (false, true) => ExpressionFunctionKind::Generator,
                (true, true) => ExpressionFunctionKind::AsyncGenerator,
            };
            ExpressionReferenceKind::Function(kind)
        }
        ExpressionInner::StringLiteral { inner, .. } if inner.value.is_empty() => {
            ExpressionReferenceKind::EmptyString
        }
        ExpressionInner::TaggedTemplate { .. } | ExpressionInner::TemplateLiteral { .. } => {
            ExpressionReferenceKind::TemplateString
        }
        _ => ExpressionReferenceKind::Code(code_desc_of_expression(false, expression).into()),
    }
}

pub fn expression_reference_for_error<M: Dupe, T: Dupe>(
    expression: &ast::expression::Expression<M, T>,
) -> ExpressionReferenceData<T> {
    ExpressionReferenceData {
        loc: expression.loc().dupe(),
        kind: expression_reference_kind_for_error(expression),
    }
}

/// Extracts a user-written type name for error messages without retaining its reason.
pub fn type_name_for_error(reason: &Reason) -> Option<FlowSmolStr> {
    match reason.desc(false) {
        Some(
            VirtualReasonDesc::RType(name) | VirtualReasonDesc::RTypeAlias(deref!((name, _, _))),
        ) => Some(name.dupe()),
        _ => None,
    }
}

/// Retains a type for error normalization while preserving a selected reason as error identity.
pub fn type_reference_with_reason_for_error(
    t: &Type,
    reason: Reason,
) -> ErrorTypeReferenceWithLocData<ALoc> {
    use flow_typing_type::type_util;

    ErrorTypeReferenceWithLocData::new(
        reason,
        type_util::loc_of_t(t).dupe(),
        type_or_type_desc_for_error(t),
    )
}

/// Builds an `instanceof` RHS error while preserving descriptions that carry
/// provenance not expressible by the normalized type.
pub fn instanceof_rhs_error(loc: ALoc, t: &Type) -> ErrorMessage<ALoc> {
    use flow_typing_errors::error_message::EInstanceofRHSData;
    use flow_typing_type::type_util;

    let rhs_desc = match t.deref() {
        TypeInner::DefT(_, def_t)
            if matches!(
                def_t.deref(),
                DefTInner::VoidT(flow_typing_type::type_::VoidSource::VoidedNull)
            ) =>
        {
            TypeOrTypeDescT::TypeDesc(ErrorTypeDesc::VoidedNull)
        }
        TypeInner::DefT(_, def_t)
            if matches!(
                def_t.deref(),
                DefTInner::NullT(flow_typing_type::type_::NullSource::Maybe)
                    | DefTInner::VoidT(flow_typing_type::type_::VoidSource::Maybe)
            ) =>
        {
            TypeOrTypeDescT::TypeDesc(ErrorTypeDesc::NullOrVoid)
        }
        _ => type_or_type_desc_for_error(t),
    };
    ErrorMessage::EInstanceofRHS(Box::new(EInstanceofRHSData {
        loc,
        rhs_loc: type_util::loc_of_t(t).dupe(),
        rhs_desc,
    }))
}

pub fn invalid_constructor_error(loc: ALoc, t: &Type) -> ErrorMessage<ALoc> {
    use flow_typing_errors::error_message::EInvalidConstructorData;
    use flow_typing_type::type_util;

    ErrorMessage::EInvalidConstructor(Box::new(EInvalidConstructorData {
        loc,
        value_loc: type_util::loc_of_t(t).dupe(),
        value_desc: type_or_type_desc_for_error(t),
    }))
}

/// Builds an invalid-prototype error that retains the type for normalization.
pub fn invalid_prototype_error(loc: ALoc, t: &Type) -> ErrorMessage<ALoc> {
    use flow_typing_errors::error_message::EInvalidPrototypeData;
    use flow_typing_type::type_util;

    ErrorMessage::EInvalidPrototype(Box::new(EInvalidPrototypeData {
        loc,
        prototype_loc: type_util::loc_of_t(t).dupe(),
        prototype_desc: type_or_type_desc_for_error(t),
    }))
}

/// Builds an invalid React create-element error referencing the identifier
/// `react_name`, whose value is `react_t`.
pub fn invalid_react_create_element_error(
    create_element_loc: ALoc,
    react_name: FlowSmolStr,
    react_t: &Type,
) -> ErrorMessage<ALoc> {
    use flow_typing_errors::error_message::EInvalidReactCreateElementData;
    use flow_typing_errors::intermediate_error_types::NamedReferenceData;
    use flow_typing_type::type_util;

    ErrorMessage::EInvalidReactCreateElement(Box::new(EInvalidReactCreateElementData {
        create_element_loc,
        react: NamedReferenceData {
            loc: type_util::loc_of_t(react_t).dupe(),
            name: react_name,
        },
    }))
}

pub fn incompatible_type_error(
    lower: &Type,
    upper: IncompatibleUpperData<ALoc>,
    use_op: Option<UseOp>,
) -> ErrorMessage<ALoc> {
    incompatible_type_error_with_lower_kind(
        lower,
        error_message_kind_of_lower(lower),
        upper,
        use_op,
    )
}

pub fn incompatible_type_error_with_lower_kind(
    lower: &Type,
    lower_kind: Option<flow_typing_errors::error_message::LowerKind>,
    upper: IncompatibleUpperData<ALoc>,
    use_op: Option<UseOp>,
) -> ErrorMessage<ALoc> {
    use flow_typing_type::type_util;

    ErrorMessage::EIncompatibleType(Box::new(EIncompatibleTypeData {
        lower_kind,
        lower_loc: type_util::loc_of_t(lower).dupe(),
        lower_def_loc: type_util::loc_of_t(lower).dupe(),
        lower_desc: type_or_type_desc_for_error(lower),
        upper,
        use_op,
    }))
}

pub fn incompatible_types_error(
    lower: &Type,
    upper: &Type,
    use_op: UseOp,
    explanation: Option<Explanation<ALoc>>,
) -> ErrorMessage<ALoc> {
    incompatible_types_error_with_branches(lower, upper, use_op, explanation, vec![])
}

pub fn incompatible_types_error_with_branches(
    lower: &Type,
    upper: &Type,
    use_op: UseOp,
    explanation: Option<Explanation<ALoc>>,
    branches: Vec<ErrorMessage<ALoc>>,
) -> ErrorMessage<ALoc> {
    ErrorMessage::EIncompatibleTypesWithUseOp(Box::new(incompatible_types_error_data(
        lower,
        upper,
        use_op,
        explanation,
        branches,
    )))
}

/// Builds the shared payload used by typed incompatibility error variants.
pub fn incompatible_types_error_data(
    lower: &Type,
    upper: &Type,
    use_op: UseOp,
    explanation: Option<Explanation<ALoc>>,
    branches: Vec<ErrorMessage<ALoc>>,
) -> EIncompatibleTypesWithUseOpData<ALoc> {
    use flow_typing_type::type_util;

    EIncompatibleTypesWithUseOpData {
        lower_loc: type_util::loc_of_t(lower).dupe(),
        lower_def_loc: type_util::loc_of_t(lower).dupe(),
        upper_loc: type_util::loc_of_t(upper).dupe(),
        upper_def_loc: type_util::loc_of_t(upper).dupe(),
        lower_desc: type_or_type_desc_for_error(lower),
        upper_desc: type_or_type_desc_for_error(upper),
        use_op,
        explanation,
        example: None,
        branches,
    }
}

// [src_cx] is the context in which the error is created, and [dst_cx] the context
// in which it is recorded.
/// Adds the error `msg` raised in `src_cx` to the context `dst_cx`.
pub fn add_output_generic<'cx>(
    src_cx: &mut Context<'cx>,
    dst_cx: ContextId,
    env: &FlowJsEnv,
    msg: ErrorMessage<ALoc>,
) -> Result<(), SpeculativeError> {
    use flow_typing_errors::flow_error::error_of_msg;

    if env.speculating() {
        if msg.defered_in_speculation() {
            env.defer_error(msg);
            Ok(())
        } else {
            if src_cx.is_verbose() {
                eprintln!(
                    "\nspeculative_error: {:?}. (score: {})",
                    msg,
                    flow_typing_errors::intermediate_error::score_of_msg(&msg)
                );
            }
            Err(SpeculativeError(Box::new(msg)))
        }
    } else {
        if src_cx.is_verbose() {
            eprintln!("\nadd_output: {:?}", msg);
        }

        let error = error_of_msg(src_cx.file().dupe(), msg);
        // catch no-loc errors early, before they get into error map
        if error
            .loc_of_error()
            .map(|loc| loc.source().is_none())
            .unwrap_or(false)
        {
            panic!("add_output: no source for error: {:?}", error);
        }

        src_cx.switch_to(dst_cx).add_error(error);
        Ok(())
    }
}

/// Decide reason order based on UB's flavor and blamability, asking the checker which files are
/// global libdefs.
pub fn ordered_reasons(cx: &Context<'_>, reasons: (Reason, Reason)) -> (Reason, Reason) {
    flow_typing_errors::flow_error::ordered_reasons(reasons, |file| cx.is_libdef(file))
}

pub fn add_output_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    msg: ErrorMessage<ALoc>,
) -> Result<(), FlowJsException> {
    let dst_cx = cx.id();
    add_output_generic(cx, dst_cx, env, msg).map_err(FlowJsException::Speculative)
}

pub fn add_output_non_speculating<'cx>(cx: &mut Context<'cx>, msg: ErrorMessage<ALoc>) {
    if let Err(err) = add_output_with_env(cx, &FlowJsEnv::entry(), msg) {
        panic!("Non speculating: {:?}", err);
    }
}

pub type ConcretizeForImportsExportsFn = Rc<dyn for<'a> Fn(&mut Context<'a>, Type) -> Type>;

pub fn exact_obj_error<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    obj_kind: &flow_typing_type::type_::ObjKind,
    use_op: UseOp,
    exact: &Type,
    l: &Type,
) -> Result<(), FlowJsException> {
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_errors::intermediate_error_types::ExactnessErrorKind;
    use flow_typing_type::type_::ObjKind;
    use flow_typing_type::type_util::reason_of_t;

    let error_kind = match obj_kind {
        ObjKind::Indexed { .. } => ExactnessErrorKind::UnexpectedIndexer,
        _ => ExactnessErrorKind::UnexpectedInexact,
    };
    add_output_with_env(
        cx,
        env,
        ErrorMessage::EIncompatibleWithExact(
            (
                type_reference_with_reason_for_error(l, reason_of_t(l).dupe()),
                type_reference_with_reason_for_error(exact, reason_of_t(exact).dupe()),
            ),
            use_op,
            error_kind,
        ),
    )
}

// Unions

/// The underlying type of the nominal type `nominal_type` where it is visible: in the file that
/// defines the opaque type, or for an opaque type with a custom error.
pub fn visible_underlying_t<'a>(
    cx: &Context<'_>,
    nominal_type: &'a flow_typing_type::type_::NominalType,
) -> Option<&'a Type> {
    use flow_typing_type::type_::nominal;
    match (&nominal_type.nominal_id, &nominal_type.underlying_t) {
        (
            nominal::Id::UserDefinedOpaqueTypeId(
                deref!(nominal::UserDefinedOpaqueTypeIdData(id, _)),
            ),
            nominal::UnderlyingT::OpaqueWithLocal { t },
        ) if id.0.source() == Some(cx.file()) => Some(t),
        (
            nominal::Id::UserDefinedOpaqueTypeId(_),
            nominal::UnderlyingT::CustomError(deref!(nominal::CustomErrorData { t, .. })),
        ) => Some(t),
        _ => None,
    }
}

/// A type that is known only through its upper bound and keeps its identity when an operation
/// narrows that bound: a type parameter, or a nominal type whose underlying type is not visible,
/// such as an opaque type outside the file that defines it or a stuck evaluation. Gives its
/// reason, its bound and its identity. A nominal type without an upper bound is bounded by
/// `mixed`, like a type parameter without a bound. Not a stuck conditional type, whose bound is
/// its branches, which mention its `infer` type parameters and the conditional type itself, nor
/// the marker that enforces union optimization.
pub fn as_bounded<'a>(
    cx: &Context<'_>,
    t: &'a Type,
) -> Option<(&'a Reason, Type, flow_typing_type::type_::BoundedId)> {
    use flow_typing_type::type_::BoundedId;
    use flow_typing_type::type_::GenericTData;
    use flow_typing_type::type_::mixed_t;
    use flow_typing_type::type_::nominal;
    match t.deref() {
        TypeInner::GenericT(
            deref!(GenericTData {
                reason,
                name,
                bound,
                id,
                no_infer,
            }),
        ) => Some((
            reason,
            bound.dupe(),
            BoundedId::Generic {
                id: id.clone(),
                name: name.dupe(),
                no_infer: *no_infer,
            },
        )),
        TypeInner::NominalT {
            reason,
            nominal_type,
        } if !matches!(
            nominal_type.nominal_id,
            nominal::Id::InternalEnforceUnionOptimized
                | nominal::Id::StuckEval(
                    nominal::StuckEvalKind::StuckEvalForConditionalType { .. }
                )
        ) && visible_underlying_t(cx, nominal_type).is_none() =>
        {
            let upper = (nominal_type.upper_t.as_ref().map(|t| t.dupe()))
                .unwrap_or_else(|| mixed_t::make(reason.dupe()));
            Some((reason, upper, BoundedId::Nominal(nominal_type.dupe())))
        }
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub enum UnionOptimizationGuardResult {
    True,
    Maybe,
    False {
        diff: flow_typing_type::type_::UnionEnumSet,
    },
}

pub fn union_optimization_guard<'cx, F>(
    cx: &mut Context<'cx>,
    comparator: F,
    l: &Type,
    u: &Type,
) -> UnionOptimizationGuardResult
where
    F: Fn(&Type, &Type) -> bool + Copy,
{
    use flow_typing_type::type_::union_rep::UnionRep;
    use flow_typing_type::type_util::type_ex_set;
    use flow_typing_visitors::type_mapper;

    type TypeSet = BTreeSet<Type>;

    fn unwrap_type<'cx>(cx: &mut Context<'cx>, t: &Type) -> Type {
        cx.find_resolved(t)
    }

    fn union_compare<'cx, F2>(
        cx: &mut Context<'cx>,
        comparator: F2,
        lts: &[Type],
        uts: &[Type],
    ) -> bool
    where
        F2: Fn(&Type, &Type) -> bool,
    {
        if cx.is_verbose() {
            eprintln!("union_compare slow");
        }
        let ts2 = type_mapper::union_flatten(cx, uts.iter().duped());
        let ts1 = type_mapper::union_flatten(cx, lts.iter().duped());
        let mut rhs_set = type_ex_set::empty();
        let mut has_str_general = false;
        let mut has_num_general = false;
        let mut has_bool_general = false;
        let mut has_bigint_general = false;
        for t in ts2.iter().duped() {
            match t.deref() {
                TypeInner::DefT(_, def) => match &**def {
                    DefTInner::StrGeneralT(_) => has_str_general = true,
                    DefTInner::NumGeneralT(_) => has_num_general = true,
                    DefTInner::BoolGeneralT => has_bool_general = true,
                    DefTInner::BigIntGeneralT(_) => has_bigint_general = true,
                    _ => {}
                },
                _ => {}
            }
            type_ex_set::add(t, &mut rhs_set);
        }
        ts1.iter().all(|t1| {
            let fast_ground = match t1.deref() {
                TypeInner::DefT(_, def) => match &**def {
                    DefTInner::StrGeneralT(_) | DefTInner::SingletonStrT { .. } => has_str_general,
                    DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. } => has_num_general,
                    DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. } => has_bool_general,
                    DefTInner::BigIntGeneralT(_) | DefTInner::SingletonBigIntT { .. } => {
                        has_bigint_general
                    }
                    _ => false,
                },
                _ => false,
            };
            fast_ground || type_ex_set::mem(t1, &rhs_set) || ts2.iter().any(|t2| comparator(t1, t2))
        })
    }

    fn union_optimization_guard_impl<'cx, F2>(
        seen: &mut TypeSet,
        cx: &mut Context<'cx>,
        comparator: F2,
        l: &Type,
        u: &Type,
    ) -> UnionOptimizationGuardResult
    where
        F2: Fn(&Type, &Type) -> bool + Copy,
    {
        match (l.deref(), u.deref()) {
            (TypeInner::UnionT(_, rep1), TypeInner::UnionT(_, rep2)) => {
                if UnionRep::same_source(rep1, rep2) {
                    return UnionOptimizationGuardResult::True;
                }
                if UnionRep::same_structure(rep1, rep2) {
                    return UnionOptimizationGuardResult::True;
                }
                // Try O(n) check, then O(n log n) check, then O(n^2) check

                // Only optimize for enums, since this is the only fast path examined below.
                // Note that optimizing both reps with [UnionRep.optimize] can potentially
                // cause a `RecursionCheck.LimitExceeded` exception. (`tests/typeapp_termination`
                // is a sanity check against that.)
                if !rep1.is_optimized_finally() {
                    rep1.optimize_enum_only(cx, |cx, iter| {
                        type_mapper::union_flatten(cx, iter.duped())
                    });
                }
                if !rep2.is_optimized_finally() {
                    rep2.optimize_enum_only(cx, |cx, iter| {
                        type_mapper::union_flatten(cx, iter.duped())
                    });
                }

                match (rep1.check_enum_with_tag(), rep2.check_enum_with_tag()) {
                    (Some((enums1, tag1)), Some((enums2, tag2))) => {
                        if enums1.is_subset(&enums2) {
                            UnionOptimizationGuardResult::True
                        } else if tag1.is_some() && tag1 == tag2 {
                            UnionOptimizationGuardResult::False {
                                diff: enums1.difference(&enums2).cloned().collect(),
                            }
                        } else {
                            UnionOptimizationGuardResult::Maybe
                        }
                    }
                    _ => {
                        let lts: Vec<Type> =
                            rep1.members_iter().map(|t| unwrap_type(cx, t)).collect();
                        let uts: Vec<Type> =
                            rep2.members_iter().map(|t| unwrap_type(cx, t)).collect();

                        if lts.len() == uts.len() && lts.iter().zip(uts.iter()).all(|(l, u)| l == u)
                        {
                            return UnionOptimizationGuardResult::True;
                        }

                        // Check if u contains l after unwrapping annots, tvars and repos types.
                        // This is faster than the n^2 case below because it avoids flattening both
                        // unions
                        let guard = |u_elem: &Type| -> bool {
                            if seen.contains(u_elem) {
                                return false;
                            }
                            seen.insert(u_elem.dupe());
                            let result = matches!(
                                union_optimization_guard_impl(seen, cx, comparator, l, u_elem),
                                UnionOptimizationGuardResult::True
                            );
                            seen.remove(u_elem);
                            result
                        };
                        if uts.iter().any(guard) {
                            return UnionOptimizationGuardResult::True;
                        }

                        // `union_compare` is potentially very expensive as it flattens the
                        // input unions. Do not perform this check on synthetic unions.
                        // Instead, allow the unfolding of the LHS union which might enable
                        // other optimized path.
                        if !rep1.is_synthetic() && union_compare(cx, comparator, &lts, &uts) {
                            return UnionOptimizationGuardResult::True;
                        }

                        UnionOptimizationGuardResult::Maybe
                    }
                }
            }
            _ => UnionOptimizationGuardResult::Maybe,
        }
    }

    union_optimization_guard_impl(&mut TypeSet::new(), cx, comparator, l, u)
}

// Optimization where an union is a subset of another. Equality modulo
// reasons is important for this optimization to be effective, since types
// are repositioned everywhere.
pub fn remove_predicate_from_union<'cx, F>(
    reason: Reason,
    cx: &mut Context<'cx>,
    predicate: F,
    rep: &flow_typing_type::type_::union_rep::UnionRep,
) -> (Type, Option<flow_aloc::ALoc>)
where
    F: Fn(&Type) -> bool,
{
    use flow_typing_type::type_util::union_of_ts;
    use flow_typing_type::type_util::union_of_ts_with_branch_locs;
    use flow_typing_visitors::type_mapper::union_flatten;
    use flow_typing_visitors::type_mapper::union_flatten_with_branch_locs;

    if rep.branch_locs().is_some() {
        let filtered = union_flatten_with_branch_locs(cx, rep)
            .into_iter()
            .filter(|(t, _)| !predicate(t))
            .collect();
        return union_of_ts_with_branch_locs(reason.dupe(), filtered, rep.union_kind())
            .unwrap_or_else(|| (flow_typing_type::type_::empty_t::why(reason), None));
    }
    let flattened = union_flatten(cx, rep.members_iter().duped());
    let filtered: Vec<Type> = flattened.into_iter().filter(|t| !predicate(t)).collect();
    (union_of_ts(reason, filtered, None), None)
}

pub fn iter_union<'cx, T, E, F, J>(
    f: F,
    init: T,
    join: J,
    cx: &mut Context<'cx>,
    trace: &DepthTrace,
    rep: &flow_typing_type::type_::union_rep::UnionRep,
    u: &ConcretizeTData,
) -> Result<T, E>
where
    F: Fn(&mut Context<'cx>, &DepthTrace, (&Type, &ConcretizeTData)) -> Result<T, E>,
    J: Fn(T, T) -> T,
{
    let mut acc = init;
    for b in rep.members_iter() {
        let r = f(cx, trace, utils_js::mk_tuple_swapped(u, b))?;
        acc = join(acc, r);
    }
    Ok(acc)
}

pub fn map_inter<'cx, F>(
    f: F,
    cx: &mut Context<'cx>,
    trace: &DepthTrace,
    rep: &inter_rep::InterRep,
    reason: Reason,
) -> Result<Type, FlowJsException>
where
    F: Fn(&mut Context<'cx>, &DepthTrace, &Type) -> Result<Type, FlowJsException>,
{
    use flow_typing_type::type_::DefT;

    let ts: Result<Vec<_>, _> = rep.members_iter().map(|t| f(cx, trace, t)).collect();
    let ts = ts?;

    Ok(match ts.len() {
        // If we have no types then this is an error.
        0 => Type::new(TypeInner::DefT(reason, DefT::new(DefTInner::EmptyT))),
        // If we only have one type then only that should be used.
        1 => ts.into_iter().next().unwrap(),
        // If we have more than one type then we make a union type.
        _ => {
            let mut iter = ts.into_iter();
            let t0 = iter.next().unwrap();
            let t1 = iter.next().unwrap();
            let rest: Vec<Type> = iter.collect();
            Type::new(TypeInner::IntersectionT(
                reason,
                inter_rep::make(t0, t1, rest.into()),
            ))
        }
    })
}

// Generics

// New generics mode: generate a GenericT from a generic
pub fn generic_of_tparam<'cx, F>(cx: &mut Context<'cx>, f: F, tparam: &TypeParam) -> Type
where
    F: FnOnce(&mut Context<'cx>, &Type) -> Type,
{
    let param_loc = tparam.reason.loc().dupe();
    let bound = f(cx, &tparam.bound);
    let id = cx.make_generic_id(tparam.name.dupe(), &param_loc, tparam.recursive);

    Type::new(TypeInner::GenericT(Box::new(GenericTData {
        reason: tparam.reason.dupe(),
        name: tparam.name.dupe(),
        id,
        bound,
        no_infer: false,
    })))
}

pub fn generic_bound<'cx>(
    cx: &mut Context<'cx>,
    prev_map: FlowOrdMap<flow_common::subst_name::SubstName, Type>,
    tparam: &TypeParam,
) -> (Type, FlowOrdMap<flow_common::subst_name::SubstName, Type>) {
    use crate::type_subst::Purpose;
    use crate::type_subst::subst;

    let generic = generic_of_tparam(
        cx,
        |cx, bound| {
            subst(
                cx,
                None,
                true,
                false,
                Purpose::Normal,
                &prev_map,
                bound.dupe(),
            )
        },
        tparam,
    );
    let mut new_map = prev_map;
    new_map.insert(tparam.name.dupe(), generic.dupe());
    (generic, new_map)
}

pub fn mk_tparams<'cx>(
    cx: &mut Context<'cx>,
    params: &[TypeParam],
) -> (
    FlowOrdMap<flow_common::subst_name::SubstName, Type>,
    Vec<Type>,
) {
    params.iter().fold(
        (FlowOrdMap::new(), Vec::new()),
        |(prev_map, mut lst), tparam| {
            let (generic, map) = generic_bound(cx, prev_map, tparam);
            lst.push(generic);
            (map, lst)
        },
    )
}

/// Whether two polymorphic types are instantiations of one TypeScript declaration: they bind the
/// same declared type parameters, and neither mentions a type parameter of an enclosing scope, as
/// the declaration itself does inside that scope. TypeScript relates such instantiations with their
/// type parameters erased, so their bounds are not compared.
pub fn instantiations_of_one_ts_declaration<'cx>(
    cx: &mut Context<'cx>,
    t1: &Type,
    t2: &Type,
) -> bool {
    let (TypeInner::DefT(_, d1), TypeInner::DefT(_, d2)) = (t1.deref(), t2.deref()) else {
        return false;
    };
    let (DefTInner::PolyT(poly1), DefTInner::PolyT(poly2)) = (d1.deref(), d2.deref()) else {
        return false;
    };
    poly1
        .strictness_kind
        .join(poly2.strictness_kind)
        .is_typescript_loose()
        && poly1.tparams_loc == poly2.tparams_loc
        && poly1.tparams.len() == poly2.tparams.len()
        && (poly1.tparams.iter())
            .zip(poly2.tparams.iter())
            .all(|(tparam1, tparam2)| tparam1.reason.loc() == tparam2.reason.loc())
        && crate::type_subst::free_var_finder(cx, None, t1).is_empty()
        && crate::type_subst::free_var_finder(cx, None, t2).is_empty()
}

pub fn poly_minimum_arity(tparams: &Vec1<TypeParam>) -> usize {
    tparams
        .iter()
        .filter(|typeparam| typeparam.default.is_none())
        .count()
}

// This typing
pub fn default_this_type<'cx>(
    cx: &mut Context<'cx>,
    needs_this_param: bool,
    func: &flow_parser::ast::function::Function<ALoc, ALoc>,
) -> Result<Type, FlowJsException> {
    use flow_parser_utils::signature_utils::this_finder;
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_type::type_::AnyErrorKind;
    use flow_typing_type::type_::any_t;
    use flow_typing_type::type_::mixed_t;

    let env = &FlowJsEnv::entry();
    let params = &func.params;
    let body = &func.body;
    let reason = Reason::new(None, params.loc.dupe());
    if this_finder::missing_this_annotation(needs_this_param, body, params) {
        add_output_with_env(
            cx,
            env,
            ErrorMessage::EMissingThisAnnotation(params.loc.dupe()),
        )?;
        Ok(any_t::error_of_kind(
            AnyErrorKind::MissingAnnotation,
            reason,
        ))
    } else {
        Ok(mixed_t::make(reason))
    }
}

// Object Subtyping

/// The key type of a string-valued property key. A symbol key has no string
/// spelling, so callers must route it through `type_of_key_name` instead.
pub fn string_key(value: FlowSmolStr, reason: &Reason) -> Type {
    use flow_typing_type::type_::DefT;

    let key_reason = reason.dupe().replace_desc(None);
    Type::new(TypeInner::DefT(
        key_reason,
        DefT::new(DefTInner::SingletonStrT {
            value,
            from_annot: false,
        }),
    ))
}

// common case checking a function as an object
pub fn quick_error_fun_as_obj<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    use_op: &UseOp,
    lower: &Type,
    statics: &Type,
    upper: &Type,
    props: &flow_typing_type::type_::properties::PropertiesMap,
) -> Result<bool, FlowJsException> {
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_type::type_::properties::PropertiesMap;

    let statics_own_props = match statics.deref() {
        TypeInner::DefT(_, def) => match def.deref() {
            DefTInner::ObjT(obj) => Some(cx.find_props(obj.props_tmap.dupe())),
            DefTInner::MixedT(_, _) => Some(PropertiesMap::new()),
            _ => None,
        },
        TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => Some(PropertiesMap::new()),
        _ => None,
    };

    match statics_own_props {
        Some(statics_own_props) => {
            let mut props_not_found = BTreeMap::new();
            for (x, p) in props.iter() {
                let optional = flow_typing_type::type_::property::is_optional(p);
                if !(optional || is_function_prototype(x) || statics_own_props.contains_key(x)) {
                    props_not_found.insert(x.dupe(), p.dupe());
                }
            }

            if props_not_found.is_empty() {
                Ok(false)
            } else if statics_own_props.is_empty() && !props.is_empty() {
                let error_message = incompatible_types_error(
                    lower,
                    upper,
                    use_op.dupe(),
                    Some(Explanation::ExplanationFunctionsWithStaticsToObject),
                );
                add_output_with_env(cx, env, error_message)?;
                Ok(true)
            } else {
                let reason = flow_typing_type::type_util::reason_of_t(lower);
                let reason_o = flow_typing_type::type_util::reason_of_t(upper);
                for x in props_not_found.keys() {
                    let err = ErrorMessage::EPropNotFoundInSubtyping(Box::new(
                        EPropNotFoundInSubtypingData {
                            prop_name: Some(x.dupe()),
                            lower: type_reference_with_reason_for_error(lower, reason.dupe()),
                            upper: type_reference_with_reason_for_error(upper, reason_o.dupe()),
                            use_op: use_op.dupe(),
                            suggestion: None,
                        },
                    ));
                    add_output_with_env(cx, env, err)?;
                }
                Ok(true)
            }
        }
        None => Ok(false),
    }
}

// Instantiation

// instantiate each param of a polymorphic type with its upper bound
pub fn instantiate_poly_param_upper_bounds<'cx>(
    cx: &mut Context<'cx>,
    typeparams: &Vec1<TypeParam>,
) -> Vec<Type> {
    use flow_data_structure_wrapper::ord_map::FlowOrdMap;

    use crate::type_subst::Purpose;
    use crate::type_subst::subst;

    let (_, list) = typeparams.iter().fold(
        (FlowOrdMap::new(), Vec::new()),
        |(mut map, mut list), tparam| {
            let t = subst(
                cx,
                None,
                true,
                false,
                Purpose::Normal,
                &map,
                tparam.bound.dupe(),
            );
            map.insert(tparam.name.dupe(), t.dupe());
            list.push(t);
            (map, list)
        },
    );
    list
}

// Builtins

pub fn emit_cacheable_env_error<'cx>(
    cx: &mut Context<'cx>,
    loc: ALoc,
    err: flow_env_builder::env_api::CacheableEnvError<ALoc>,
) {
    emit_cacheable_env_error_with_env(cx, &FlowJsEnv::entry(), loc, err)
}

fn emit_cacheable_env_error_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    loc: ALoc,
    err: flow_env_builder::env_api::CacheableEnvError<ALoc>,
) {
    use flow_env_builder::env_api::CacheableEnvError;
    use flow_typing_errors::error_message::BindingError;
    use flow_typing_errors::error_message::ErrorMessage;

    let msg = match err {
        CacheableEnvError::ReferencedBeforeDeclaration { name, def_loc } => {
            ErrorMessage::EBindingError(Box::new((
                BindingError::EReferencedBeforeDeclaration,
                loc,
                Name::new(name),
                def_loc,
            )))
        }
        CacheableEnvError::BuiltinNameLookupFailed(name) => {
            ErrorMessage::EBuiltinNameLookupFailed(Box::new(EBuiltinNameLookupFailedData {
                loc,
                name,
            }))
        }
        CacheableEnvError::UmdGlobalValueInModule(name) => {
            ErrorMessage::EUmdGlobalValueInModule(Box::new(EUmdGlobalValueInModuleData {
                loc,
                name,
            }))
        }
        CacheableEnvError::IllegalArguments => ErrorMessage::EIllegalArguments(loc),
    };
    add_output_with_env(cx, env, msg).unwrap()
}

pub fn lookup_builtin_module_error<'cx>(
    cx: &mut Context<'cx>,
    module_name: &flow_data_structure_wrapper::smol_str::FlowSmolStr,
    loc: ALoc,
) -> Result<Type, FlowJsException> {
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_type::type_::AnySource;

    let env = &FlowJsEnv::entry();
    let module_name_str = module_name.dupe();
    let potential_generator = cx
        .missing_module_generators()
        .iter()
        .find(|(pattern, _)| pattern.is_match(module_name_str.as_str()))
        .map(|(_, generator)| flow_data_structure_wrapper::smol_str::FlowSmolStr::new(generator));

    add_output_with_env(
        cx,
        env,
        ErrorMessage::EBuiltinModuleLookupFailed(Box::new(EBuiltinModuleLookupFailedData {
            loc: loc.dupe(),
            potential_generator,
            name: module_name_str,
        })),
    )?;

    let reason = Reason::new(None, loc);
    Ok(Type::new(TypeInner::AnyT(
        reason,
        AnySource::AnyError(Some(flow_typing_type::type_::AnyErrorKind::UnresolvedName)),
    )))
}

/// The specifier resolved to a global libdef (a `[libs]` file), which is not a
/// module. Report a dedicated, actionable error at the import site instead of
/// the misleading cannot-resolve-module.
pub fn cannot_import_global_libdef_error<'cx>(
    cx: &mut Context<'cx>,
    module_name: &flow_data_structure_wrapper::smol_str::FlowSmolStr,
    libdef_name: &flow_data_structure_wrapper::smol_str::FlowSmolStr,
    loc: ALoc,
) -> Result<Type, FlowJsException> {
    use flow_typing_errors::error_message::ECannotImportGlobalLibdefData;
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_type::type_::AnySource;

    add_output_with_env(
        cx,
        &FlowJsEnv::entry(),
        ErrorMessage::ECannotImportGlobalLibdef(Box::new(ECannotImportGlobalLibdefData {
            loc: loc.dupe(),
            module_name: module_name.dupe(),
            libdef_name: libdef_name.dupe(),
        })),
    )?;

    let reason = Reason::new(None, loc);
    Ok(Type::new(TypeInner::AnyT(
        reason,
        AnySource::AnyError(Some(flow_typing_type::type_::AnyErrorKind::UnresolvedName)),
    )))
}

fn lookup_builtin_name_error(
    name: &str,
    loc: ALoc,
) -> Result<
    Type,
    (
        Type,
        Vec<flow_env_builder::env_api::CacheableEnvError<ALoc>>,
    ),
> {
    use flow_env_builder::env_api::CacheableEnvError;
    use flow_typing_type::type_::AnySource;

    let reason = Reason::new(None, loc);
    let any_t = Type::new(TypeInner::AnyT(
        reason,
        AnySource::AnyError(Some(flow_typing_type::type_::AnyErrorKind::UnresolvedName)),
    ));
    Err((
        any_t,
        vec![CacheableEnvError::BuiltinNameLookupFailed(
            flow_data_structure_wrapper::smol_str::FlowSmolStr::new(name),
        )],
    ))
}

pub fn lookup_builtin_value_result<'cx>(
    cx: &mut Context<'cx>,
    x: &str,
    reason: Reason,
) -> Result<
    Type,
    (
        Type,
        Vec<flow_env_builder::env_api::CacheableEnvError<ALoc>>,
    ),
> {
    use flow_env_builder::env_api::CacheableEnvError;
    use flow_typing_type::type_util::mod_reason_of_t;

    if let Some((_, t)) = cx.builtin_value_opt(x) {
        return Ok(mod_reason_of_t(&|_| reason.dupe(), &t));
    }
    // Every non-library file is a module, and TypeScript does not let modules use UMD globals as
    // values.
    match cx.builtin_umd_value_opt(x) {
        Some((_, t)) if cx.is_global_lib_context() => Ok(mod_reason_of_t(&|_| reason.dupe(), &t)),
        Some((_, t)) => Err((
            mod_reason_of_t(&|_| reason.dupe(), &t),
            vec![CacheableEnvError::UmdGlobalValueInModule(FlowSmolStr::new(
                x,
            ))],
        )),
        None => lookup_builtin_name_error(x, reason.loc().dupe()),
    }
}

pub fn lookup_builtin_type_result<'cx>(
    cx: &mut Context<'cx>,
    x: &str,
    reason: Reason,
) -> Result<
    Type,
    (
        Type,
        Vec<flow_env_builder::env_api::CacheableEnvError<ALoc>>,
    ),
> {
    use flow_typing_type::type_util::mod_reason_of_t;

    match cx.builtin_type_opt(x) {
        Some((_, t)) => Ok(mod_reason_of_t(&|_| reason.dupe(), &t)),
        None => lookup_builtin_name_error(x, reason.loc().dupe()),
    }
}

fn apply_errors<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: Reason,
    result: Result<
        Type,
        (
            Type,
            Vec<flow_env_builder::env_api::CacheableEnvError<ALoc>>,
        ),
    >,
) -> Type {
    match result {
        Ok(t) => t,
        Err((t, errs)) => {
            for err in errs {
                emit_cacheable_env_error_with_env(cx, env, reason.loc().dupe(), err);
            }
            t
        }
    }
}

pub fn lookup_builtin_value<'cx>(cx: &mut Context<'cx>, x: &str, reason: Reason) -> Type {
    let env = &FlowJsEnv::entry();
    let result = lookup_builtin_value_result(cx, x, reason.dupe());
    apply_errors(cx, env, reason, result)
}

pub fn lookup_builtin_type<'cx>(cx: &mut Context<'cx>, x: &str, reason: Reason) -> Type {
    lookup_builtin_type_with_env(cx, &FlowJsEnv::entry(), x, reason)
}

pub fn lookup_builtin_type_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    x: &str,
    reason: Reason,
) -> Type {
    let result = lookup_builtin_type_result(cx, x, reason.dupe());
    apply_errors(cx, env, reason, result)
}

pub fn lookup_builtin_typeapp<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    x: &str,
    targs: Vec<Type>,
    strictness_kind: TypeStrictnessKind,
) -> Type {
    lookup_builtin_typeapp_with_env(cx, &FlowJsEnv::entry(), reason, x, targs, strictness_kind)
}

fn lookup_builtin_typeapp_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: Reason,
    x: &str,
    targs: Vec<Type>,
    strictness_kind: TypeStrictnessKind,
) -> Type {
    use flow_typing_type::type_util::typeapp;

    let t = lookup_builtin_type_with_env(cx, env, x, reason.dupe());
    typeapp(false, false, reason, t, targs, strictness_kind)
}

pub fn is_builtin_class_id<'cx>(
    class_ref: &str,
    class_id: flow_aloc::ALocId,
    cx: &mut Context<'cx>,
) -> bool {
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::PolyTData;

    match cx.builtin_type_opt(class_ref) {
        Some((_, t)) => {
            if let TypeInner::OpenT(tvar) = t.deref() {
                let id = tvar.id();
                if let Constraints::FullyResolved(s) = cx.find_constraints(id as i32) {
                    let s = s.clone();
                    let forced = cx.force_fully_resolved_tvar(&s);
                    if let TypeInner::DefT(_, def_t) = forced.deref() {
                        match def_t.deref() {
                            DefTInner::PolyT(deref!(PolyTData { t_out, .. })) => {
                                if let TypeInner::DefT(_, inner_def_t) = t_out.deref() {
                                    if let DefTInner::ClassT(class_inner) = inner_def_t.deref() {
                                        let ref_class_id = match class_inner.deref() {
                                            TypeInner::DefT(_, def_t) => {
                                                if let DefTInner::InstanceT(inst_type) =
                                                    def_t.deref()
                                                {
                                                    Some(inst_type.inst.class_id.dupe())
                                                } else {
                                                    None
                                                }
                                            }
                                            TypeInner::ThisInstanceT(
                                                deref!(ThisInstanceTData { instance, .. }),
                                            ) => Some(instance.inst.class_id.dupe()),
                                            _ => None,
                                        };
                                        if let Some(ref_class_id) = ref_class_id {
                                            return class_id == ref_class_id;
                                        }
                                    }
                                }
                            }
                            DefTInner::ClassT(class_inner) => {
                                let ref_class_id = match class_inner.deref() {
                                    TypeInner::DefT(_, def_t) => {
                                        if let DefTInner::InstanceT(inst_type) = def_t.deref() {
                                            Some(inst_type.inst.class_id.dupe())
                                        } else {
                                            None
                                        }
                                    }
                                    TypeInner::ThisInstanceT(
                                        deref!(ThisInstanceTData { instance, .. }),
                                    ) => Some(instance.inst.class_id.dupe()),
                                    _ => None,
                                };
                                if let Some(ref_class_id) = ref_class_id {
                                    return class_id == ref_class_id;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            false
        }
        _ => false,
    }
}

pub fn builtin_react_element_nominal_id<'cx>(
    cx: &mut Context<'cx>,
) -> Option<flow_typing_type::type_::nominal::Id> {
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::PolyTData;
    use flow_typing_type::type_::TypeTKind;

    match cx.builtin_type_opt("ExactReactElement_DEPRECATED") {
        Some((_, t)) => {
            if let TypeInner::OpenT(tvar) = t.deref() {
                let id = tvar.id();
                if let Constraints::FullyResolved(s) = cx.find_constraints(id as i32) {
                    let s = s.clone();
                    let forced = cx.force_fully_resolved_tvar(&s);
                    if let TypeInner::DefT(_, def_t) = forced.deref() {
                        if let DefTInner::PolyT(deref!(PolyTData { t_out, .. })) = def_t.deref() {
                            if let TypeInner::DefT(_, inner_def_t) = t_out.deref() {
                                if let DefTInner::TypeT(TypeTKind::OpaqueKind, inner_type) =
                                    inner_def_t.deref()
                                {
                                    if let TypeInner::NominalT { nominal_type, .. } =
                                        inner_type.deref()
                                    {
                                        return Some(nominal_type.nominal_id.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
            None
        }
        _ => None,
    }
}

pub fn builtin_react_element_type<'cx>(cx: &mut Context<'cx>) -> Option<Type> {
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::TypeTKind;

    let (_, t) = cx.builtin_type_opt("React$ElementType")?;
    let TypeInner::OpenT(tvar) = t.deref() else {
        return None;
    };
    let Constraints::FullyResolved(s) = cx.find_constraints(tvar.id() as i32) else {
        return None;
    };
    let s = s.clone();
    let forced = cx.force_fully_resolved_tvar(&s);
    let TypeInner::DefT(_, def_t) = forced.deref() else {
        return None;
    };
    match def_t.deref() {
        DefTInner::TypeT(TypeTKind::TypeAliasKind, inner_type) => Some(inner_type.dupe()),
        _ => None,
    }
}

pub fn builtin_react_renders_exactly_nominal_id<'cx>(
    cx: &mut Context<'cx>,
) -> Option<flow_typing_type::type_::nominal::Id> {
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::PolyTData;
    use flow_typing_type::type_::TypeTKind;

    match cx.builtin_type_opt("React$RendersExactly") {
        Some((_, t)) => {
            if let TypeInner::OpenT(tvar) = t.deref() {
                let id = tvar.id();
                if let Constraints::FullyResolved(s) = cx.find_constraints(id as i32) {
                    let s = s.clone();
                    let forced = cx.force_fully_resolved_tvar(&s);
                    if let TypeInner::DefT(_, def_t) = forced.deref() {
                        if let DefTInner::PolyT(deref!(PolyTData { t_out, .. })) = def_t.deref() {
                            if let TypeInner::DefT(_, inner_def_t) = t_out.deref() {
                                if let DefTInner::TypeT(TypeTKind::OpaqueKind, inner_type) =
                                    inner_def_t.deref()
                                {
                                    if let TypeInner::NominalT { nominal_type, .. } =
                                        inner_type.deref()
                                    {
                                        return Some(nominal_type.nominal_id.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
            None
        }
        _ => None,
    }
}

pub fn enum_proto<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: Reason,
    enum_object_t: Type,
    enum_value_t: Type,
    representation_t: Type,
) -> Type {
    // The member access that reads the prototype applies `$EnumProto`.
    let strictness_kind = cx.type_strictness_kind();
    lookup_builtin_typeapp_with_env(
        cx,
        env,
        reason,
        "$EnumProto",
        vec![enum_object_t, enum_value_t, representation_t],
        strictness_kind,
    )
}

// Determines whether a property name should be considered "munged"/private when
// the `munge_underscores` config option is set.
pub fn is_munged_prop_name_with_munge(name: &Name, should_munge_underscores: bool) -> bool {
    signature_utils::is_munged_property_name(name) && should_munge_underscores
}

pub fn is_munged_prop_name<'cx>(cx: &Context<'cx>, name: &Name) -> bool {
    is_munged_prop_name_with_munge(name, cx.should_munge_underscores())
}

pub fn obj_key_mirror<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    o: &flow_typing_type::type_::ObjType,
    reason_op: &Reason,
) -> Type {
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::FieldData;
    use flow_typing_type::type_::Flags;
    use flow_typing_type::type_::ObjType;
    use flow_typing_type::type_::Property;
    use flow_typing_type::type_::PropertyInner;

    let map_field = |key: &Name| -> Type {
        match key {
            // A symbol-typed key mirrors to its `unique symbol` type, not a string literal.
            Name::Symbol(_) => {
                let r = reason_op.dupe().replace_desc(None);
                type_of_key_name_with_env(env, key.dupe(), &r)
            }
            Name::Str(key_str) => {
                let key_str = key_str.dupe();
                let reason = reason_op.dupe().replace_desc(None);
                Type::new(TypeInner::DefT(
                    reason,
                    DefT::new(DefTInner::SingletonStrT {
                        from_annot: true,
                        value: key_str,
                    }),
                ))
            }
        }
    };

    let props = cx.find_props(o.props_tmap.dupe());
    let mut new_props = BTreeMap::new();
    for (name, prop) in props.iter() {
        match prop.deref() {
            PropertyInner::Field(fd) => {
                let new_type = map_field(name);
                new_props.insert(
                    name.dupe(),
                    Property::new(PropertyInner::Field(FieldData {
                        extra_locs: fd.preferred_def_locs_extra(),
                        key_loc: fd.key_loc.dupe(),
                        type_: new_type,
                        polarity: fd.polarity,
                        optional: fd.optional,
                    })),
                );
            }
            _ => {
                new_props.insert(name.dupe(), prop.dupe());
            }
        }
    }
    let props_tmap = cx.generate_property_map(new_props.into());
    let obj_kind = crate::obj_type::map_dicts(
        |dict| flow_typing_type::type_::DictType {
            dict_name: dict.dict_name.dupe(),
            key: dict.key.dupe(),
            value: dict.key.dupe(),
            dict_polarity: dict.dict_polarity,
            entry_loc: None,
        },
        o.flags.obj_kind.clone(),
    );
    let flags = Flags {
        obj_kind,
        react_dro: o.flags.react_dro.clone(),
    };
    let reason = reason_op.dupe().replace_desc(None);
    Type::new(TypeInner::DefT(
        reason,
        DefT::new(DefTInner::ObjT(
            ObjType {
                flags,
                props_tmap,
                proto_t: o.proto_t.dupe(),
                call_t: o.call_t,
                strictness_kind: o.strictness_kind,
                literal: ObjLiteral::NonLiteral,
            }
            .into(),
        )),
    ))
}

pub fn namespace_type_with_values_type<'cx>(
    cx: &mut Context<'cx>,
    namespace_symbol: flow_common::flow_symbol::Symbol,
    values_type: Type,
    types: &std::collections::BTreeMap<Name, flow_typing_type::type_::NamedSymbol>,
) -> Type {
    use flow_common::polarity::Polarity;
    use flow_typing_type::type_::FieldData;
    use flow_typing_type::type_::NamespaceType;
    use flow_typing_type::type_::Property;
    use flow_typing_type::type_::PropertyInner;
    use flow_typing_type::type_::properties::PropertiesMap;

    let mk_prop = |symbol: &flow_typing_type::type_::NamedSymbol| -> Property {
        let (type_, optional) = (symbol.type_.dupe(), symbol.optional);
        Property::new(PropertyInner::Field(FieldData {
            extra_locs: flow_typing_type::type_::FieldExtraLocs::of_preferred_def_locs(
                symbol.preferred_def_locs.clone(),
            ),
            key_loc: symbol.name_loc.dupe(),
            type_,
            polarity: Polarity::Positive,
            optional,
        }))
    };

    let types_props: PropertiesMap = types
        .iter()
        .map(|(name, symbol)| (name.dupe(), mk_prop(symbol)))
        .collect();
    let types_tmap = cx.generate_property_map(types_props);
    let type_only_values_tmap = cx.generate_property_map(PropertiesMap::new());
    Type::new(TypeInner::NamespaceT(std::rc::Rc::new(NamespaceType {
        namespace_symbol,
        values_type,
        types_tmap,
        type_only_values_tmap,
    })))
}

pub fn namespace_type<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    namespace_symbol: flow_common::flow_symbol::Symbol,
    values: &std::collections::BTreeMap<Name, flow_typing_type::type_::NamedSymbol>,
    types: &std::collections::BTreeMap<Name, flow_typing_type::type_::NamedSymbol>,
    strictness_kind: TypeStrictnessKind,
) -> Type {
    use flow_common::polarity::Polarity;
    use flow_typing_type::type_::FieldData;
    use flow_typing_type::type_::ObjKind;
    use flow_typing_type::type_::Property;
    use flow_typing_type::type_::PropertyInner;
    use flow_typing_type::type_::properties::PropertiesMap;

    let mk_prop = |symbol: &flow_typing_type::type_::NamedSymbol| -> Property {
        let (type_, optional) = (symbol.type_.dupe(), symbol.optional);
        Property::new(PropertyInner::Field(FieldData {
            extra_locs: flow_typing_type::type_::FieldExtraLocs::of_preferred_def_locs(
                symbol.preferred_def_locs.clone(),
            ),
            key_loc: symbol.name_loc.dupe(),
            type_,
            polarity: Polarity::Positive,
            optional,
        }))
    };

    let props: PropertiesMap = values
        .iter()
        .map(|(name, symbol)| (name.dupe(), mk_prop(symbol)))
        .collect();

    let proto = Type::new(TypeInner::ObjProtoT(reason.dupe()));
    let values_type = crate::obj_type::mk_with_proto_and_strictness(
        cx,
        reason.dupe(),
        ObjKind::Exact,
        None,
        Some(props),
        None,
        proto,
        strictness_kind,
        ObjLiteral::NonLiteral,
    );
    namespace_type_with_values_type(cx, namespace_symbol, values_type, types)
}

/// What a qualified name `M.X` of an annotation reads from the namespace `M`.
pub enum NamespaceMember {
    /// The type export `X`.
    TypeExport(Type),
    /// The value `X` for type-only use, read like a value export.
    TypeOnlyValue(Type),
    /// The value export `X`, read from `ns.values_type`.
    ValueExport,
}

/// The member `name` of the namespace `ns` that a qualified name reads in `meaning`.
pub fn namespace_member<'cx>(
    cx: &mut Context<'cx>,
    ns: &flow_typing_type::type_::NamespaceType,
    name: &Name,
    meaning: QualifiedMeaning,
) -> NamespaceMember {
    let has_value_export = match (meaning, ns.values_type.deref()) {
        (QualifiedMeaning::Type, _) => false,
        (QualifiedMeaning::Typeof, TypeInner::DefT(_, deref!(DefTInner::ObjT(obj)))) => {
            cx.find_props(obj.props_tmap.dupe()).contains_key(name)
        }
        (QualifiedMeaning::Typeof, _) => true,
        (QualifiedMeaning::Alias, TypeInner::DefT(_, deref!(DefTInner::ObjT(obj)))) => {
            cx.find_props(obj.props_tmap.dupe()).contains_key(name)
        }
        (QualifiedMeaning::Alias, _) => false,
    };
    if has_value_export {
        return NamespaceMember::ValueExport;
    }
    let read = |cx: &mut Context<'cx>, tmap: properties::Id| {
        cx.find_props(tmap)
            .get(name)
            .and_then(flow_typing_type::type_::property::read_t)
    };
    let type_export = read(cx, ns.types_tmap.dupe()).map(NamespaceMember::TypeExport);
    let type_only_value =
        read(cx, ns.type_only_values_tmap.dupe()).map(NamespaceMember::TypeOnlyValue);
    // A type and a value re-exported for type-only use can share a name: `typeof` reads the
    // value, the other meanings the type.
    let member = match meaning {
        QualifiedMeaning::Typeof => type_only_value.or(type_export),
        QualifiedMeaning::Type | QualifiedMeaning::Alias => type_export.or(type_only_value),
    };
    member.unwrap_or(NamespaceMember::ValueExport)
}

/// Whether a concrete type export is not known to be a value, so that `typeof` can't read it:
/// a type (an alias, an interface, a namespace without values), or `any`, which `typeof` of an
/// `import type` binding doesn't read either.
pub fn is_type_only_export<'cx>(cx: &mut Context<'cx>, t: &Type) -> bool {
    match t.deref() {
        TypeInner::DefT(_, deref!(DefTInner::TypeT(..))) => true,
        TypeInner::DefT(_, deref!(DefTInner::ClassT(inst))) => match inst.deref() {
            TypeInner::ThisInstanceT(deref!(ThisInstanceTData { instance, .. })) => {
                matches!(instance.inst.inst_kind, InstanceKind::InterfaceKind { .. })
            }
            TypeInner::DefT(_, deref!(DefTInner::InstanceT(instance))) => {
                matches!(instance.inst.inst_kind, InstanceKind::InterfaceKind { .. })
            }
            _ => false,
        },
        TypeInner::DefT(_, deref!(DefTInner::PolyT(deref!(PolyTData { t_out, .. })))) => {
            is_type_only_export(cx, t_out)
        }
        TypeInner::NamespaceT(ns) => match ns.values_type.deref() {
            TypeInner::DefT(_, deref!(DefTInner::ObjT(obj))) => {
                cx.find_props(obj.props_tmap.dupe()).is_empty()
            }
            _ => false,
        },
        TypeInner::AnyT(..) => true,
        _ => false,
    }
}

// TS enums (.ts/.d.ts) are represented as a NamespaceT whose symbol kind is
// [SymbolEnum]: its values_type is an exact object of literal-typed members and
// its types_tmap maps each member to a TypeT-wrapped singleton. These helpers
// are the single source of truth for (a) recognizing that representation and
// (b) computing its meaning as a *bare* type — the union of the member literals.
// The producers that build the representation live in ts_enum.rs
// (ts_enum.rs's mk_ts_enum_namespace for local checking and
// type_sig_merge.rs's merge_ts_enum_namespace for signatures); the consumers (the
// value->type transforms, inspection-concretization, and the import value/type
// classifier) call these.
pub fn is_ts_enum_symbol(namespace_symbol: &flow_common::flow_symbol::Symbol) -> bool {
    namespace_symbol.kind() == flow_common::flow_symbol::SymbolKind::SymbolEnum
}

// The member literal types of a TS enum, read out of its [types_tmap] and
// unwrapped from the [TypeT] wrappers the representation stores them in. Shared
// by [ts_enum_member_union] and the normalizer.rs rendering of a TS enum as a
// type. Entries that are not TypeT-wrapped are dropped: the representation never
// produces them, and a malformed one should not leak into the result.
pub fn ts_enum_member_types<'cx>(
    cx: &mut Context<'cx>,
    types_tmap: flow_typing_type::type_::properties::Id,
) -> Vec<Type> {
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::property;

    // [NameUtils.Map.values] (OCaml [WrappedMap.values]) folds with a prepend, so
    // it yields values in descending key order; mirror that with [rev] so the
    // member union renders in the same order as the OCaml [.exp].
    cx.find_props(types_tmap)
        .iter()
        .rev()
        .filter_map(|(_, p)| match property::read_t(p) {
            Some(t) => match t.deref() {
                TypeInner::DefT(_, def_t) => match def_t.deref() {
                    DefTInner::TypeT(_, inner) => Some(inner.dupe()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
        .collect()
}

pub fn ts_enum_member_union<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    types_tmap: flow_typing_type::type_::properties::Id,
) -> Type {
    use flow_typing_type::type_util::union_of_ts;

    union_of_ts(reason, ts_enum_member_types(cx, types_tmap), None)
}

pub fn obj_is_readonlyish(obj: &flow_typing_type::type_::ObjType) -> bool {
    obj.flags.react_dro.is_some()
}

pub fn is_exception_to_react_dro(propref: &flow_typing_type::type_::PropRef) -> bool {
    use flow_typing_type::type_::PropRef;
    match propref {
        PropRef::Named { name, .. } => name.matches_str("current"),
        _ => false,
    }
}

/// Substitutes `this` into the instance of a this-abstracted class or interface `c`.
pub fn this_specialize_instance<'cx>(
    cx: &mut Context<'cx>,
    c: &Type,
    inst_r: &Reason,
    i: &flow_typing_type::type_::InstanceT,
    subst_name: &flow_common::subst_name::SubstName,
    this: &Type,
) -> Type {
    use flow_data_structure_wrapper::ord_map::FlowOrdMap;
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;

    use crate::flow_cache;
    use crate::type_subst;

    if let Some(t) = flow_cache::this_specialize::find(cx, c, this) {
        return t;
    }
    let mut map = FlowOrdMap::new();
    map.insert(subst_name.dupe(), this.dupe());
    let i = type_subst::subst_instance_type(
        cx,
        None,
        true,
        false,
        type_subst::Purpose::Normal,
        &map,
        i,
    );
    let t = Type::new(TypeInner::DefT(
        inst_r.dupe(),
        DefT::new(DefTInner::InstanceT(std::rc::Rc::new(i))),
    ));
    flow_cache::this_specialize::add(cx, c.dupe(), this.dupe(), t.dupe());
    t
}

// Fix a this-abstracted instance type by tying a "knot": assume that the
// fixpoint is some `this`, substitute it as This in the instance type, and
// finally return the result as `this`.
pub fn fix_this_instance<'cx>(
    cx: &mut Context<'cx>,
    reason: Reason,
    reason_i: Reason,
    i: &flow_typing_type::type_::InstanceT,
    is_this: bool,
    this_name: flow_common::subst_name::SubstName,
) -> Type {
    use flow_data_structure_wrapper::ord_map::FlowOrdMap;
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;

    use crate::flow_cache;
    use crate::type_subst;

    // Keyed by the instance alone: every reference to it, wherever it is repositioned, is the
    // same fixed instance, as `this` within it is, which stands where the instance is defined.
    let cache_key = Type::new(TypeInner::DefT(
        flow_common::reason::locationless_reason(None),
        DefT::new(DefTInner::InstanceT(std::rc::Rc::new(i.dupe()))),
    ));
    let at_reason_i = |fixed: Type| match fixed.deref() {
        TypeInner::DefT(_, def_t) => Type::new(TypeInner::DefT(reason_i.dupe(), def_t.dupe())),
        _ => fixed,
    };
    if let Some(cached) = flow_cache::fix::find(cx, is_this, &cache_key) {
        return at_reason_i(cached);
    }
    let def_loc = if i.inst.class_id != ALocId::none() {
        i.inst.class_id.0.dupe()
    } else {
        reason_i.loc().dupe()
    };
    let def_desc = match (&i.inst.class_name, &i.inst.inst_kind) {
        (Some(name), _) => Some(VirtualReasonDesc::RType(name.dupe())),
        (None, InstanceKind::ClassKind) => Some(VirtualReasonDesc::RType(FlowSmolStr::new_inline(
            "<<anonymous class>>",
        ))),
        (None, _) => reason_i.desc(false).cloned(),
    };
    let def_reason = Reason::new(def_desc, def_loc);

    // Knot-tying: result_cell will hold the computed result once available.
    // The `this` tvar's forcing closure reads from result_cell.
    let result_cell: std::rc::Rc<std::cell::RefCell<Option<Type>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    let result_cell_c = result_cell.dupe();

    let this = flow_typing_tvar::mk_fully_resolved_lazy(
        cx,
        def_reason.dupe(),
        true,
        move |_cx: &mut Context<'_>| Ok(result_cell_c.borrow().as_ref().unwrap().dupe()),
    );
    let this_generic = if is_this {
        Type::new(TypeInner::GenericT(Box::new(GenericTData {
            id: cx.make_generic_id(this_name.dupe(), def_reason.loc(), false),
            reason,
            name: this_name.dupe(),
            bound: this,
            no_infer: false,
        })))
    } else {
        this
    };
    let mut map = FlowOrdMap::new();
    map.insert(this_name, this_generic);
    let subst_i = type_subst::subst_instance_type(
        cx,
        None,
        true,
        false,
        type_subst::Purpose::Normal,
        &map,
        i,
    );
    let result = Type::new(TypeInner::DefT(
        def_reason,
        DefT::new(DefTInner::InstanceT(std::rc::Rc::new(subst_i))),
    ));
    flow_cache::fix::add(cx, is_this, cache_key, result.dupe());
    *result_cell.borrow_mut() = Some(result.dupe());
    at_reason_i(result)
}

pub trait InstantiationHelper {
    fn is_subtype<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        t1: Type,
        t2: Type,
    ) -> Result<(), FlowJsException>;

    fn unify<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        t1: Type,
        t2: Type,
    ) -> Result<(), FlowJsException>;
}

pub mod instantiation_kit {
    use std::rc::Rc;

    use dupe::Dupe;
    use dupe::OptionDupedExt;
    use flow_aloc::ALoc;
    use flow_common::reason::Reason;
    use flow_common::subst_name::SubstName;
    use flow_typing_context::Context;
    use flow_typing_errors::error_message::ETooFewTypeArgsData;
    use flow_typing_errors::error_message::ETooManyTypeArgsData;
    use flow_typing_flow_js_env::FlowJsEnv;
    use flow_typing_type::type_::DepthTrace;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeArgsKey;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::TypeParam;
    use flow_typing_type::type_::TypeParamBoundData;
    use flow_typing_type::type_::TypeStrictnessKind;
    use flow_typing_type::type_::UseOp;
    use flow_typing_type::type_::VirtualFrameUseOp;
    use flow_typing_type::type_::poly;
    use vec1::Vec1;

    use super::FlowJsException;
    use super::InstantiationHelper;
    use super::add_output_with_env;
    use super::poly_minimum_arity;
    use crate::type_subst::Purpose;
    use crate::type_subst::subst_entries;
    use crate::type_subst::subst_type_app;
    use crate::type_subst::type_app_join;

    /// How instantiating a polymorphic definition checks its type arguments: their number,
    /// reported at the operation that instantiates it with them, where they are written, and each
    /// one against the bound of its type parameter.
    #[derive(Clone)]
    pub enum TypeArgCheck {
        /// Not at all: the instantiation expands a type application of the polymorphic type `id`,
        /// written with this strictness. Its arguments are checked where it is written, with
        /// `validate_type_args`, so expanding it does not check them again.
        TypeApp(poly::Id, TypeStrictnessKind),
        /// Not at all: the type arguments are the bounds of the type parameters, which stand in
        /// for arguments that nothing constrains, as when the statics of a polymorphic class are
        /// read. The bound of a parameter that refers to the parameter does not satisfy itself,
        /// e.g. `Comparable<T>` is no `Comparable<Comparable<T>>` for `T extends Comparable<T>`.
        Bounds,
        /// Bounds are checked by subtyping.
        Subtype,
        /// Bounds are checked by unification.
        Unify,
    }

    // Instantiate a polymorphic definition given type arguments (paired with their AST
    // locations when explicitly written in source).
    pub fn instantiate_poly_with_targs<'cx, H: InstantiationHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
        check: TypeArgCheck,
        tparams_loc: ALoc,
        xs: &Vec1<TypeParam>,
        t: Type,
        ts: Vec<(Type, Option<ALoc>)>,
    ) -> Result<(Type, Vec<(Type, SubstName)>), FlowJsException> {
        if !matches!(check, TypeArgCheck::TypeApp(..)) {
            check_type_arg_count(
                cx,
                env,
                reason_op.loc().dupe(),
                reason_tapp,
                Some(&t),
                tparams_loc,
                xs,
                ts.len(),
                false,
            )?;
        }
        let (map, all_ts) = type_arg_map(cx, &use_op, reason_op, xs, ts);
        check_bounds::<H>(cx, env, trace, &use_op, &check, xs, &map)?;

        let entries = map.iter().map(|(k, v, _)| (k, v));
        let substituted_t = match check {
            TypeArgCheck::TypeApp(id, strictness_kind) => subst_type_app(
                cx,
                Some(use_op),
                env.in_implicit_instantiation(),
                entries,
                &id,
                t,
                strictness_kind,
            ),
            TypeArgCheck::Bounds | TypeArgCheck::Subtype | TypeArgCheck::Unify => subst_entries(
                cx,
                Some(use_op),
                true,
                env.in_implicit_instantiation(),
                Purpose::Normal,
                entries,
                t,
            ),
        };
        Ok((substituted_t, all_ts))
    }

    pub fn type_arg_arity_target(
        loc: ALoc,
        reason_tapp: &Reason,
        t_out: Option<&Type>,
    ) -> flow_common::error_ref::TypeArgArityTarget<ALoc> {
        use std::ops::Deref;

        use flow_common::error_ref::ErrorReference;
        use flow_common::error_ref::TypeArgArityTarget;
        use flow_typing_type::type_::ComponentKind;
        use flow_typing_type::type_::DefTInner;
        use flow_typing_type::type_util;

        if let Some(t_out) = t_out
            && let TypeInner::DefT(_, def_t) = t_out.deref()
            && let DefTInner::ReactAbstractComponentT(c) = def_t.deref()
        {
            let name = match &c.component_kind {
                ComponentKind::Nominal(_, name, _) => Some(name.dupe()),
                ComponentKind::Structural => None,
            };
            return TypeArgArityTarget::Component(loc, name);
        }
        if let Some(desc) = reason_tapp.desc(false) {
            return TypeArgArityTarget::Reference(ErrorReference::new(loc, Some(desc.clone())));
        }
        if let Some(t_out) = t_out {
            if let TypeInner::DefT(_, def_t) = t_out.deref()
                && matches!(def_t.deref(), DefTInner::FunT(..))
            {
                return TypeArgArityTarget::FunctionType(loc);
            }
            if let Some(desc) = type_util::reason_of_t(t_out).desc(false) {
                return TypeArgArityTarget::Reference(ErrorReference::new(loc, Some(desc.clone())));
            }
            return TypeArgArityTarget::Type(loc);
        }
        TypeArgArityTarget::FunctionType(loc)
    }

    /// Checks the type arguments of a type application where it is written: their number, and
    /// each one against the bound of its type parameter.
    pub fn validate_type_args<'cx, H: InstantiationHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
        t_out: Option<&Type>,
        tparams_loc: ALoc,
        xs: &Vec1<TypeParam>,
        ts: Vec<(Type, ALoc)>,
    ) -> Result<(), FlowJsException> {
        check_type_arg_count(
            cx,
            env,
            reason_tapp.loc().dupe(),
            reason_tapp,
            t_out,
            tparams_loc,
            xs,
            ts.len(),
            false,
        )?;
        let ts = ts.into_iter().map(|(t, loc)| (t, Some(loc))).collect();
        let (map, _) = type_arg_map(cx, &use_op, reason_op, xs, ts);
        check_bounds::<H>(cx, env, trace, &use_op, &TypeArgCheck::Subtype, xs, &map)
    }

    /// Reports a wrong number of type arguments where they are written, at `loc`. With
    /// `missing_inferred`, the missing ones are inferred, so only extra ones are reported.
    pub fn check_type_arg_count<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        loc: ALoc,
        reason_tapp: &Reason,
        t_out: Option<&Type>,
        tparams_loc: ALoc,
        xs: &Vec1<TypeParam>,
        num_targs: usize,
        missing_inferred: bool,
    ) -> Result<(), FlowJsException> {
        use flow_typing_errors::error_message::ErrorMessage;

        if num_targs > xs.len() {
            add_output_with_env(
                cx,
                env,
                ErrorMessage::ETooManyTypeArgs(Box::new(ETooManyTypeArgsData {
                    reason_tapp: type_arg_arity_target(loc, reason_tapp, t_out),
                    arity_loc: tparams_loc,
                    maximum_arity: xs.len() as i32,
                })),
            )
        } else if !missing_inferred
            && xs
                .iter()
                .skip(num_targs)
                .any(|typeparam| typeparam.default.is_none())
        {
            add_output_with_env(
                cx,
                env,
                ErrorMessage::ETooFewTypeArgs(Box::new(ETooFewTypeArgsData {
                    reason_tapp: type_arg_arity_target(loc, reason_tapp, t_out),
                    arity_loc: tparams_loc,
                    minimum_arity: poly_minimum_arity(xs) as i32,
                })),
            )
        } else {
            Ok(())
        }
    }

    /// Maps each type parameter to its type argument (and optional AST location), or to its
    /// default when the argument is missing.
    fn type_arg_map<'cx>(
        cx: &mut Context<'cx>,
        use_op: &UseOp,
        reason_op: &Reason,
        xs: &Vec1<TypeParam>,
        ts: Vec<(Type, Option<ALoc>)>,
    ) -> (Vec<(SubstName, Type, Option<ALoc>)>, Vec<(Type, SubstName)>) {
        use flow_typing_type::type_::AnySource;

        let mut map: Vec<(SubstName, Type, Option<ALoc>)> = Vec::with_capacity(xs.len());
        let mut remaining_ts = ts.into_iter();
        let mut all_ts: Vec<(Type, SubstName)> = Vec::with_capacity(xs.len());

        for typeparam in xs.iter() {
            let (t_val, targ_loc, new_all_ts_entry) =
                match (typeparam.default.as_ref(), remaining_ts.next()) {
                    (Some(default), None) => {
                        // fewer arguments than params and we have a default
                        let substituted = subst_entries(
                            cx,
                            Some(use_op.dupe()),
                            true,
                            false,
                            Purpose::Normal,
                            map.iter().map(|(k, v, _)| (k, v)),
                            default.dupe(),
                        );
                        (
                            substituted,
                            None,
                            Some((default.dupe(), typeparam.name.dupe())),
                        )
                    }
                    (None, None) => {
                        // fewer arguments than params but no default
                        let any_t =
                            Type::new(TypeInner::AnyT(reason_op.dupe(), AnySource::AnyError(None)));
                        (any_t, None, None)
                    }
                    (_, Some((t_arg, loc))) => {
                        (t_arg.dupe(), loc, Some((t_arg, typeparam.name.dupe())))
                    }
                };

            if let Some(entry) = new_all_ts_entry {
                all_ts.push(entry);
            }

            if let Some((_, slot_t, slot_loc)) =
                map.iter_mut().find(|(k, _, _)| k == &typeparam.name)
            {
                *slot_t = t_val;
                *slot_loc = targ_loc;
            } else {
                map.push((typeparam.name.dupe(), t_val, targ_loc));
            }
        }

        (map, all_ts)
    }

    fn check_bounds<'cx, H: InstantiationHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        check: &TypeArgCheck,
        xs: &Vec1<TypeParam>,
        map: &[(SubstName, Type, Option<ALoc>)],
    ) -> Result<(), FlowJsException> {
        let unify = match check {
            TypeArgCheck::TypeApp(..) | TypeArgCheck::Bounds => return Ok(()),
            TypeArgCheck::Subtype => false,
            TypeArgCheck::Unify => true,
        };
        if env.in_implicit_instantiation() {
            return Ok(());
        }
        for typeparam in xs.iter() {
            let (_, t_val, targ_loc) = map
                .iter()
                .find(|(k, _, _)| k == &typeparam.name)
                .expect("every type parameter should have a type argument");
            let frame = UseOp::frame(
                VirtualFrameUseOp::TypeParamBound(Box::new(TypeParamBoundData {
                    name: typeparam.name.dupe(),
                    targ_loc: targ_loc.dupe(),
                })),
                use_op.dupe(),
            );
            let bound_subst = subst_entries(
                cx,
                Some(use_op.dupe()),
                true,
                false,
                Purpose::Normal,
                map.iter().map(|(k, v, _)| (k, v)),
                typeparam.bound.dupe(),
            );

            if unify {
                H::unify(cx, env, trace, frame, t_val.dupe(), bound_subst)?;
            } else {
                H::is_subtype(cx, env, trace, frame, t_val.dupe(), bound_subst)?;
            }
        }
        Ok(())
    }

    pub fn mk_typeapp_of_poly<'cx, H: InstantiationHelper>(
        cx: &mut Context<'cx>,
        trace: DepthTrace,
        use_op: UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
        id: flow_typing_type::type_::poly::Id,
        tparams_loc: ALoc,
        xs: &Vec1<TypeParam>,
        t: Type,
        ts: Rc<[Type]>,
        strictness_kind: TypeStrictnessKind,
    ) -> Result<Type, FlowJsException> {
        mk_typeapp_of_poly_with_env::<H>(
            cx,
            &FlowJsEnv::entry(),
            trace,
            use_op,
            reason_op,
            reason_tapp,
            id,
            tparams_loc,
            xs,
            t,
            ts,
            strictness_kind,
        )
    }

    /// Expands a type application, written with `strictness_kind`, of the polymorphic type `id`.
    pub fn mk_typeapp_of_poly_with_env<'cx, H: InstantiationHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
        id: flow_typing_type::type_::poly::Id,
        tparams_loc: ALoc,
        xs: &Vec1<TypeParam>,
        t: Type,
        ts: Rc<[Type]>,
        strictness_kind: TypeStrictnessKind,
    ) -> Result<Type, FlowJsException> {
        let key = (
            id.dupe(),
            TypeArgsKey::of(&ts),
            type_app_join(&t, strictness_kind),
        );
        if let Some(cached_t) = cx.subst_cache().get(&key).duped() {
            return Ok(cached_t);
        }

        let (result_t, _) = instantiate_poly_with_targs::<H>(
            cx,
            env,
            trace,
            use_op,
            reason_op,
            reason_tapp,
            TypeArgCheck::TypeApp(id.dupe(), strictness_kind),
            tparams_loc.dupe(),
            xs,
            t,
            ts.iter().map(|t| (t.dupe(), None)).collect(),
        )?;

        cx.subst_cache_mut().insert(key, result_t.dupe());

        Ok(result_t)
    }

    pub fn instantiate_poly<'cx, H: InstantiationHelper>(
        cx: &mut Context<'cx>,
        trace: DepthTrace,
        use_op: UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
        unify_bounds: bool,
        tparams_loc: ALoc,
        xs: &Vec1<TypeParam>,
        t: Type,
    ) -> Result<(Type, Vec<(Type, SubstName)>), FlowJsException> {
        instantiate_poly_with_env::<H>(
            cx,
            &FlowJsEnv::entry(),
            trace,
            use_op,
            reason_op,
            reason_tapp,
            unify_bounds,
            tparams_loc,
            xs,
            t,
        )
    }

    // Instantiate a polymorphic definition with the bounds of its type parameters, the only
    // sensible type arguments when nothing solves them.
    pub fn instantiate_poly_with_env<'cx, H: InstantiationHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: UseOp,
        reason_op: &Reason,
        reason_tapp: &Reason,
        unify_bounds: bool,
        tparams_loc: ALoc,
        xs: &Vec1<TypeParam>,
        t: Type,
    ) -> Result<(Type, Vec<(Type, SubstName)>), FlowJsException> {
        let ts: Vec<(Type, Option<ALoc>)> = xs
            .iter()
            .map(|typeparam| (typeparam.bound.dupe(), None))
            .collect();

        instantiate_poly_with_targs::<H>(
            cx,
            env,
            trace,
            use_op,
            reason_op,
            reason_tapp,
            if unify_bounds {
                TypeArgCheck::Unify
            } else {
                TypeArgCheck::Subtype
            },
            tparams_loc,
            xs,
            t,
            ts,
        )
    }
}

pub fn mk_distributive_tparam_replacement<'cx>(cx: &mut Context<'cx>, distributed_t: Type) -> Type {
    use flow_typing_type::type_util::reason_of_t;

    use crate::type_subst::free_var_finder;

    if type_util::is_atomic_leaf_type(&distributed_t) {
        flow_typing_tvar::mk_fully_resolved(cx, reason_of_t(&distributed_t).dupe(), distributed_t)
    } else if matches!(distributed_t.deref(), TypeInner::OpenT(_))
        || !free_var_finder(cx, None, &distributed_t).is_empty()
    {
        distributed_t
    } else {
        flow_typing_tvar::mk_fully_resolved(cx, reason_of_t(&distributed_t).dupe(), distributed_t)
    }
}

pub fn mk_distributive_tparam_subst_fn<'cx>(
    cx: &mut Context<'cx>,
    use_op: Option<UseOp>,
    name: flow_common::subst_name::SubstName,
    distributed_t: Type,
) -> impl Fn(&mut Context<'_>, Type) -> Type + use<> {
    use crate::type_subst::Purpose;
    use crate::type_subst::subst_single;

    let distributed_t = mk_distributive_tparam_replacement(cx, distributed_t);

    move |cx: &mut Context<'_>, t: Type| -> Type {
        subst_single(
            cx,
            use_op.dupe(),
            true,
            false,
            Purpose::Normal,
            name.dupe(),
            distributed_t.dupe(),
            t,
        )
    }
}

pub fn substitute_mapped_type_distributive_tparams<'cx>(
    cx: &mut Context<'cx>,
    use_op: Option<UseOp>,
    distributive_tparam_name: Option<flow_common::subst_name::SubstName>,
    property_type: Type,
    name_type: Option<Type>,
    homomorphic: flow_typing_type::type_::MappedTypeHomomorphicFlag,
    source: Type,
) -> (
    Type,
    Option<Type>,
    flow_typing_type::type_::MappedTypeHomomorphicFlag,
) {
    use flow_typing_type::type_::MappedTypeHomomorphicFlag;

    match distributive_tparam_name {
        None => (property_type, name_type, homomorphic),
        Some(name) => {
            let subst_fn = mk_distributive_tparam_subst_fn(cx, use_op, name, source);

            let homomorphic_prime = match &homomorphic {
                MappedTypeHomomorphicFlag::SemiHomomorphic(t) => {
                    MappedTypeHomomorphicFlag::SemiHomomorphic(subst_fn(cx, t.dupe()))
                }
                MappedTypeHomomorphicFlag::Homomorphic
                | MappedTypeHomomorphicFlag::Unspecialized => homomorphic.dupe(),
            };

            (
                subst_fn(cx, property_type),
                name_type.map(|t| subst_fn(cx, t)),
                homomorphic_prime,
            )
        }
    }
}

pub mod value_to_type_reference_transform {
    use std::ops::Deref;

    use dupe::Dupe;
    use flow_aloc::ALoc;
    use flow_common::reason::Reason;
    use flow_typing_context::Context;
    use flow_typing_errors::error_message::EMissingTypeArgsData;
    use flow_typing_errors::error_message::EnumMemberUsedAsTypeData;
    use flow_typing_errors::error_message::EnumReferenceData;
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_flow_js_env::FlowJsEnv;
    use flow_typing_type::type_::AnyErrorKind;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::PlaceholderTData;
    use flow_typing_type::type_::PolyTData;
    use flow_typing_type::type_::ThisInstanceTData;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::TypeTKind;
    use flow_typing_type::type_::UseOp;
    use flow_typing_type::type_::any_t;
    use flow_typing_type::type_util;
    use flow_typing_type::type_util::reason_of_t;

    use super::FlowJsException;
    use super::add_output_with_env;
    use super::description_name_for_error;
    use super::fix_this_instance;
    use super::lookup_builtin_type_with_env;
    use super::type_reference_at_loc_for_error;
    use super::type_reference_with_reason_for_error;
    use super::value_as_type_reference_for_error;
    use crate::type_subst::Purpose;
    use crate::type_subst::subst;

    // A value that cannot be used as a type is reported where the reference is written, not
    // when a type application of it is expanded.
    fn add_annot_output<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        from_typeapp: bool,
        msg: ErrorMessage<ALoc>,
    ) -> Result<(), FlowJsException> {
        if from_typeapp {
            Ok(())
        } else {
            add_output_with_env(cx, env, msg)
        }
    }

    // a component syntax value annotation becomes React$RendersExactly of that component
    fn run_on_abstract_component<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason_op: &Reason,
        strictness_kind: flow_typing_type::type_::TypeStrictnessKind,
        l: Type,
    ) -> Type {
        use flow_typing_type::type_util;

        let elem_reason = reason_op.dupe().replace_desc(None);

        let builtin_t =
            lookup_builtin_type_with_env(cx, env, "React$RendersExactly", elem_reason.dupe());

        type_util::typeapp(
            false,
            false,
            elem_reason,
            builtin_t,
            vec![l],
            strictness_kind,
        )
    }

    pub fn run_on_concrete_type<'cx>(
        cx: &mut Context<'cx>,
        use_op: UseOp,
        reason_op: &Reason,
        kind: TypeTKind,
        strictness_kind: flow_typing_type::type_::TypeStrictnessKind,
        t: Type,
    ) -> Result<Type, FlowJsException> {
        run_on_concrete_type_with_env(
            cx,
            &FlowJsEnv::entry(),
            use_op,
            reason_op,
            kind,
            false,
            strictness_kind,
            None,
            t,
        )
    }

    pub fn run_on_concrete_type_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        reason_op: &Reason,
        kind: TypeTKind,
        from_typeapp: bool,
        caller_strictness_kind: flow_typing_type::type_::TypeStrictnessKind,
        this_t: Option<&Type>,
        t: Type,
    ) -> Result<Type, FlowJsException> {
        use flow_data_structure_wrapper::ord_map::FlowOrdMap;
        use flow_typing_errors::error_message::EnumErrorKind;
        use flow_typing_type::type_::AnySource;

        match t.deref() {
            TypeInner::DefT(reason, def_t) => match def_t.deref() {
                DefTInner::PolyT(deref!(PolyTData { tparams, t_out, .. }))
                    if kind == TypeTKind::RenderTypeKind
                        && matches!(
                            t_out.deref(),
                            TypeInner::DefT(_, inner)
                                if matches!(inner.deref(), DefTInner::ReactAbstractComponentT(_))
                        ) =>
                {
                    let mut subst_map = FlowOrdMap::default();
                    for tparam in tparams.iter() {
                        let any_untyped =
                            Type::new(TypeInner::AnyT(reason_op.dupe(), AnySource::Untyped));
                        subst_map.insert(tparam.name.dupe(), any_untyped);
                    }

                    let substituted = subst(
                        cx,
                        Some(use_op),
                        true,
                        false,
                        Purpose::Normal,
                        &subst_map,
                        t_out.dupe(),
                    );

                    Ok(run_on_abstract_component(
                        cx,
                        env,
                        reason_op,
                        caller_strictness_kind,
                        substituted,
                    ))
                }

                DefTInner::PolyT(
                    deref!(PolyTData {
                        kind: poly_kind,
                        tparams_loc,
                        tparams: ids,
                        t_out,
                        id,
                        strictness_kind,
                    }),
                ) if kind == TypeTKind::RenderTypeKind
                    && let TypeInner::DefT(_, inner) = t_out.deref()
                    && let DefTInner::TypeT(TypeTKind::ImportTypeofKind, inner_t) =
                        inner.deref()
                    && let TypeInner::AnnotT(_, t_out_mono, _) = inner_t.deref() =>
                {
                    // `renders` over `import typeof` of a generic component must
                    // behave like `renders` over the component itself. Unwrap the
                    // alias to a polymorphic component and recurse so the direct
                    // renders arm above applies.
                    let poly = type_util::poly_type_of_tparam_list(
                        id.dupe(),
                        tparams_loc.dupe(),
                        ids.dupe(),
                        t_out_mono.dupe(),
                        *strictness_kind,
                        *poly_kind,
                    );
                    run_on_concrete_type_with_env(
                        cx,
                        env,
                        use_op,
                        reason_op,
                        kind,
                        from_typeapp,
                        caller_strictness_kind,
                        this_t,
                        poly,
                    )
                }

                DefTInner::PolyT(
                    deref!(PolyTData {
                        kind: poly_kind,
                        tparams_loc,
                        tparams: ids,
                        t_out,
                        id,
                        strictness_kind,
                    }),
                ) if let TypeInner::DefT(_, inner) = t_out.deref()
                    && let DefTInner::TypeT(TypeTKind::ImportTypeofKind, inner_t) =
                        inner.deref()
                    && let TypeInner::AnnotT(_, t_out_mono, _) = inner_t.deref() =>
                {
                    // `import typeof` of a generic function, class, or component is a
                    // parameterized alias over the typeof of the body. Using it bare
                    // must behave like `typeof v` (keep the polymorphism) rather than
                    // reporting missing-type-arg, so rebuild the polymorphic typeof
                    // from the alias pieces.
                    let poly = type_util::poly_type_of_tparam_list(
                        id.dupe(),
                        tparams_loc.dupe(),
                        ids.dupe(),
                        t_out_mono.dupe(),
                        *strictness_kind,
                        *poly_kind,
                    );
                    Ok(type_util::typeof_annotation(reason_op.dupe(), poly, None))
                }

                DefTInner::PolyT(
                    deref!(PolyTData {
                        tparams_loc,
                        tparams: ids,
                        ..
                    }),
                ) => {
                    let tparams_loc = tparams_loc.dupe();

                    let min_arity = ids.iter().filter(|tp| tp.default.is_none()).count() as i32;
                    add_annot_output(
                        cx,
                        env,
                        from_typeapp,
                        ErrorMessage::EMissingTypeArgs(Box::new(EMissingTypeArgsData {
                            loc: reason_op.loc().dupe(),
                            type_: type_reference_with_reason_for_error(&t, reason.dupe()),
                            arity_loc: tparams_loc,
                            min_arity,
                            max_arity: ids.len() as i32,
                        })),
                    )?;

                    Ok(any_t::error(reason.dupe()))
                }

                DefTInner::ClassT(it) => {
                    // a class value annotation becomes the instance type
                    match it.deref() {
                        TypeInner::ThisInstanceT(
                            deref!(ThisInstanceTData {
                                reason: inst_r,
                                instance: i,
                                is_this,
                                subst_name: this_name,
                            }),
                        ) => match this_t {
                            Some(this_t) => Ok(super::this_specialize_instance(
                                cx, &t, inst_r, i, this_name, this_t,
                            )),
                            None => Ok(fix_this_instance(
                                cx,
                                reason_op.dupe(),
                                inst_r.dupe(),
                                i,
                                *is_this,
                                this_name.dupe(),
                            )),
                        },
                        _ => Ok(it.dupe()),
                    }
                }

                DefTInner::TypeT(_, inner_t) => Ok(inner_t.dupe()),
                // A `unique symbol` value used in a type position resolves to its
                // own `unique symbol` type, so a value-level symbol binding can
                // key a type-body member (`interface I { [s]: T }`). Distinct
                // symbols stay distinct.
                DefTInner::UniqueSymbolT(_) => Ok(t.dupe()),
                // an enum object value annotation becomes the enum type
                DefTInner::EnumObjectT { enum_value_t, .. } => Ok(enum_value_t.dupe()),
                DefTInner::EnumValueT(enum_info) => {
                    add_annot_output(
                        cx,
                        env,
                        from_typeapp,
                        ErrorMessage::EEnumError(EnumErrorKind::EnumMemberUsedAsType(Box::new(
                            EnumMemberUsedAsTypeData {
                                loc: reason_op.loc().dupe(),
                                description_name: description_name_for_error(reason_op),
                                enum_: EnumReferenceData {
                                    loc: type_util::loc_of_t(&t).dupe(),
                                    name: enum_info.enum_name().map(Dupe::dupe),
                                },
                            },
                        ))),
                    )?;
                    Ok(any_t::error(reason_op.dupe()))
                }

                DefTInner::ReactAbstractComponentT(_) => Ok(run_on_abstract_component(
                    cx,
                    env,
                    reason_op,
                    caller_strictness_kind,
                    t.dupe(),
                )),

                DefTInner::EmptyT => {
                    add_annot_output(
                        cx,
                        env,
                        from_typeapp,
                        ErrorMessage::EValueUsedAsType {
                            reference: value_as_type_reference_for_error(reason_op),
                            value: type_reference_at_loc_for_error(&t, reason_op.loc().dupe()),
                        },
                    )?;
                    Ok(any_t::error(reason.dupe()))
                }

                _ => {
                    add_annot_output(
                        cx,
                        env,
                        from_typeapp,
                        ErrorMessage::EValueUsedAsType {
                            reference: value_as_type_reference_for_error(reason_op),
                            value: type_reference_at_loc_for_error(&t, reason_op.loc().dupe()),
                        },
                    )?;
                    Ok(any_t::error(reason_of_t(&t).dupe()))
                }
            },

            TypeInner::ThisInstanceT(
                deref!(ThisInstanceTData {
                    reason: inst_r,
                    instance: i,
                    subst_name: this_name,
                    ..
                }),
            ) if let Some(this_t) = this_t => Ok(super::this_specialize_instance(
                cx, &t, inst_r, i, this_name, this_t,
            )),

            // A TS enum used as a bare type is the union of its member literal types. Any
            // other namespace value used as a type is an error and falls through to the
            // catch-all below.
            TypeInner::NamespaceT(ns) if super::is_ts_enum_symbol(&ns.namespace_symbol) => Ok(
                super::ts_enum_member_union(cx, reason_op.dupe(), ns.types_tmap.dupe()),
            ),

            TypeInner::AnyT(r, AnySource::AnyError(Some(AnyErrorKind::MissingAnnotation))) => {
                add_annot_output(
                    cx,
                    env,
                    from_typeapp,
                    ErrorMessage::EValueUsedAsType {
                        reference: value_as_type_reference_for_error(reason_op),
                        value: type_reference_at_loc_for_error(&t, reason_op.loc().dupe()),
                    },
                )?;
                Ok(any_t::error(r.dupe()))
            }

            // Short-circut as we already error on the unresolved name.
            TypeInner::AnyT(_, AnySource::AnyError(_)) => Ok(t),
            TypeInner::AnyT(r, _)
            | TypeInner::PlaceholderT(deref!(PlaceholderTData { reason: r, .. })) => {
                add_annot_output(
                    cx,
                    env,
                    from_typeapp,
                    ErrorMessage::EAnyValueUsedAsType {
                        reference: value_as_type_reference_for_error(reason_op),
                        value: type_reference_at_loc_for_error(&t, reason_op.loc().dupe()),
                    },
                )?;
                Ok(any_t::error(r.dupe()))
            }

            _ => {
                add_annot_output(
                    cx,
                    env,
                    from_typeapp,
                    ErrorMessage::EValueUsedAsType {
                        reference: value_as_type_reference_for_error(reason_op),
                        value: type_reference_at_loc_for_error(&t, reason_op.loc().dupe()),
                    },
                )?;
                Ok(any_t::error(reason_of_t(&t).dupe()))
            }
        }
    }
}

// Imports

pub fn check_nonstrict_import<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    is_strict: bool,
    imported_is_strict: bool,
    reason: &Reason,
) -> Result<(), FlowJsException> {
    if is_strict && !imported_is_strict {
        let loc = reason.loc().dupe();
        add_output_with_env(cx, env, ErrorMessage::ENonstrictImport(loc))?;
    }
    Ok(())
}

// **************************************************************************
// * Module imports                                                         *
// *                                                                        *
// * The process of importing from a module consists of reading from the    *
// * foreign ModuleT type and generating a user-visible construct from it.  *
// *                                                                        *
// * For CommonJS imports (AKA 'require()'), if the foreign module is an ES *
// * module we generate an object whose properties correspond to each of    *
// * the named exports of the foreign module. If the foreign module is also *
// * a CommonJS module, use the type of the foreign CommonJS exports value  *
// * directly.                                                              *
// *                                                                        *
// * For ES imports (AKA `import` statements), simply generate a model of   *
// * an ES ModuleNamespace object from the individual named exports of the  *
// * foreign module. This object can then be passed up to "userland"        *
// * directly (via `import * as`) or it can be used to extract individual   *
// * exports from the foreign module (via `import {}` and `import X from`). *
// **************************************************************************

// *********************************************************************
// * `import type` creates a properly-parameterized type alias for the *
// * remote type -- but only for particular, valid remote types.       *
// *********************************************************************

/*
  TODO: This rule allows interpreting an object as a type!

  It is currently used to work with modules that export named types,
  e.g. 'react' or 'immutable'. For example, one can do

  `import type React from 'react'`

  followed by uses of `React` as a container of types in (say) type
  definitions like

  `type C = React.Component<any,any,any>`

  Fortunately, in that case `React` is stored as a type binding in the
  environment, so it cannot be used as a value.

  However, removing this special case causes no loss of expressibility
  (while making the model simpler). For example, in the above example we
  can write

  `import type { Component } from 'react'`

  followed by (say)

  `type C = Component<any,any,any>`

  Overall, we should be able to (at least conceptually) desugar `import
  type` to `import` followed by `type`.
*/
pub mod import_type_t_kit {
    use std::ops::Deref;

    use dupe::Dupe;
    use flow_common::reason::Reason;
    use flow_data_structure_wrapper::smol_str::FlowSmolStr;
    use flow_typing_context::Context;
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_type::type_::AnySource;
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::InstanceKind;
    use flow_typing_type::type_::PolyTData;
    use flow_typing_type::type_::ThisInstanceTData;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::TypeTKind;
    use flow_typing_type::type_util;

    use super::add_output_non_speculating;
    use super::fix_this_instance;
    use super::mk_tparams;

    pub fn canonicalize_imported_type<'cx>(
        cx: &mut Context<'cx>,
        reason: Reason,
        t: &Type,
    ) -> Option<Type> {
        match t.deref() {
            TypeInner::DefT(_, def_t) => match def_t.deref() {
                // fix this-abstracted class when used as a type
                DefTInner::ClassT(inst) => match inst.deref() {
                    TypeInner::ThisInstanceT(
                        deref!(ThisInstanceTData {
                            reason: r,
                            instance: i,
                            is_this,
                            subst_name: this_name,
                        }),
                    ) => {
                        let fixed = fix_this_instance(
                            cx,
                            reason.dupe(),
                            r.dupe(),
                            i,
                            *is_this,
                            this_name.dupe(),
                        );
                        let inner = match &i.inst.inst_kind {
                            InstanceKind::InterfaceKind { .. } => {
                                DefTInner::TypeT(TypeTKind::ImportClassKind, fixed)
                            }
                            InstanceKind::ClassKind | InstanceKind::RecordKind { .. } => {
                                DefTInner::ClassT(fixed)
                            }
                        };
                        Some(Type::new(TypeInner::DefT(reason, DefT::new(inner))))
                    }
                    _ => Some(Type::new(TypeInner::DefT(
                        reason,
                        DefT::new(DefTInner::TypeT(TypeTKind::ImportClassKind, inst.dupe())),
                    ))),
                },

                // delay fixing a polymorphic this-abstracted class until it is specialized,
                // by transforming the instance type to a type application
                DefTInner::PolyT(
                    deref!(PolyTData {
                        kind: poly_kind,
                        tparams_loc,
                        tparams: typeparams,
                        t_out,
                        id,
                        strictness_kind,
                    }),
                ) => match t_out.deref() {
                    TypeInner::DefT(_, inner_def) => match inner_def.deref() {
                        DefTInner::ClassT(inst) => match inst.deref() {
                            TypeInner::ThisInstanceT(
                                deref!(ThisInstanceTData { instance: i, .. }),
                            ) => {
                                let (_, targs) = mk_tparams(cx, typeparams);
                                let tapp = type_util::implicit_typeapp(
                                    t.dupe(),
                                    targs,
                                    None,
                                    *strictness_kind,
                                );
                                let new_id = flow_typing_type::type_::poly::Id::generate_id();
                                let inner = match &i.inst.inst_kind {
                                    InstanceKind::InterfaceKind { .. } => {
                                        Type::new(TypeInner::DefT(
                                            reason,
                                            DefT::new(DefTInner::TypeT(
                                                TypeTKind::ImportClassKind,
                                                tapp,
                                            )),
                                        ))
                                    }
                                    InstanceKind::ClassKind | InstanceKind::RecordKind { .. } => {
                                        type_util::class_type(tapp, None)
                                    }
                                };
                                Some(type_util::poly_type_of_tparam_list(
                                    new_id,
                                    tparams_loc.dupe(),
                                    typeparams.dupe(),
                                    inner,
                                    *strictness_kind,
                                    *poly_kind,
                                ))
                            }
                            _ => {
                                let type_t = Type::new(TypeInner::DefT(
                                    reason,
                                    DefT::new(DefTInner::TypeT(
                                        TypeTKind::ImportClassKind,
                                        inst.dupe(),
                                    )),
                                ));
                                Some(type_util::poly_type_of_tparam_list(
                                    id.dupe(),
                                    tparams_loc.dupe(),
                                    typeparams.dupe(),
                                    type_t,
                                    *strictness_kind,
                                    *poly_kind,
                                ))
                            }
                        },
                        DefTInner::TypeT(_, _) => Some(t.dupe()),
                        DefTInner::ReactAbstractComponentT(_) => Some(t.dupe()),
                        _ => None,
                    },
                    _ => None,
                },

                DefTInner::EnumObjectT { enum_value_t, .. } => Some(Type::new(TypeInner::DefT(
                    reason,
                    DefT::new(DefTInner::TypeT(
                        TypeTKind::ImportEnumKind,
                        enum_value_t.dupe(),
                    )),
                ))),
                DefTInner::ReactAbstractComponentT(_) => Some(t.dupe()),
                DefTInner::TypeT(_, _) => Some(t.dupe()),
                _ => None,
            },

            TypeInner::NamespaceT(_) => Some(t.dupe()),
            TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => Some(t.dupe()),
            _ => None,
        }
    }

    pub fn on_concrete_type<'cx>(
        cx: &mut Context<'cx>,
        reason: Reason,
        export_name: &str,
        exported_type: Type,
    ) -> Type {
        if export_name == "default"
            && let TypeInner::DefT(_, def_t) = exported_type.deref()
            && matches!(def_t.deref(), DefTInner::ObjT(_))
        {
            return exported_type;
        }

        match canonicalize_imported_type(cx, reason.dupe(), &exported_type) {
            Some(imported_t) => imported_t,
            None => {
                add_output_non_speculating(
                    cx,
                    ErrorMessage::EImportValueAsType(Box::new((
                        reason.loc().dupe(),
                        FlowSmolStr::new(export_name),
                    ))),
                );
                Type::new(TypeInner::AnyT(reason, AnySource::AnyError(None)))
            }
        }
    }
}

// ************************************************************************
// * `import typeof` creates a properly-parameterized type alias for the  *
// * "typeof" the remote export.                                          *
// ************************************************************************

pub mod import_typeof_t_kit {
    use std::ops::Deref;

    use dupe::Dupe;
    use flow_common::reason::Reason;
    use flow_data_structure_wrapper::smol_str::FlowSmolStr;
    use flow_typing_context::Context;
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_type::type_::AnySource;
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::PolyTData;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::TypeTKind;
    use flow_typing_type::type_util;

    use super::add_output_non_speculating;

    pub fn on_concrete_type<'cx>(
        cx: &mut Context<'cx>,
        reason: Reason,
        export_name: &str,
        l: &Type,
    ) -> Type {
        match l.deref() {
            TypeInner::DefT(_, def_t) => match def_t.deref() {
                DefTInner::PolyT(
                    deref!(PolyTData {
                        tparams_loc,
                        kind: poly_kind,
                        tparams: typeparams,
                        t_out,
                        strictness_kind,
                        ..
                    }),
                ) => match t_out.deref() {
                    TypeInner::DefT(_, inner_def) => match inner_def.deref() {
                        DefTInner::ClassT(inst)
                            if matches!(inst.deref(), TypeInner::ThisInstanceT(..)) =>
                        {
                            let typeof_t =
                                type_util::typeof_annotation(reason.dupe(), l.dupe(), None);
                            Type::new(TypeInner::DefT(
                                reason,
                                DefT::new(DefTInner::TypeT(TypeTKind::ImportTypeofKind, typeof_t)),
                            ))
                        }
                        DefTInner::ClassT(_)
                        | DefTInner::FunT(_, _)
                        | DefTInner::ReactAbstractComponentT(_) => {
                            let typeof_t =
                                type_util::typeof_annotation(reason.dupe(), t_out.dupe(), None);
                            let new_id = flow_typing_type::type_::poly::Id::generate_id();
                            type_util::poly_type_of_tparam_list(
                                new_id,
                                tparams_loc.dupe(),
                                typeparams.dupe(),
                                Type::new(TypeInner::DefT(
                                    reason,
                                    DefT::new(DefTInner::TypeT(
                                        TypeTKind::ImportTypeofKind,
                                        typeof_t,
                                    )),
                                )),
                                *strictness_kind,
                                *poly_kind,
                            )
                        }
                        DefTInner::TypeT(_, _) => {
                            add_output_non_speculating(
                                cx,
                                ErrorMessage::EImportTypeAsTypeof(Box::new((
                                    reason.loc().dupe(),
                                    FlowSmolStr::new(export_name),
                                ))),
                            );
                            Type::new(TypeInner::AnyT(reason, AnySource::AnyError(None)))
                        }
                        _ => {
                            let typeof_t =
                                type_util::typeof_annotation(reason.dupe(), l.dupe(), None);
                            Type::new(TypeInner::DefT(
                                reason,
                                DefT::new(DefTInner::TypeT(TypeTKind::ImportTypeofKind, typeof_t)),
                            ))
                        }
                    },
                    _ => {
                        let typeof_t = type_util::typeof_annotation(reason.dupe(), l.dupe(), None);
                        Type::new(TypeInner::DefT(
                            reason,
                            DefT::new(DefTInner::TypeT(TypeTKind::ImportTypeofKind, typeof_t)),
                        ))
                    }
                },

                DefTInner::TypeT(_, _) => {
                    add_output_non_speculating(
                        cx,
                        ErrorMessage::EImportTypeAsTypeof(Box::new((
                            reason.loc().dupe(),
                            FlowSmolStr::new(export_name),
                        ))),
                    );
                    Type::new(TypeInner::AnyT(reason, AnySource::AnyError(None)))
                }

                _ => {
                    let typeof_t = type_util::typeof_annotation(reason.dupe(), l.dupe(), None);
                    Type::new(TypeInner::DefT(
                        reason,
                        DefT::new(DefTInner::TypeT(TypeTKind::ImportTypeofKind, typeof_t)),
                    ))
                }
            },

            _ => {
                let typeof_t = type_util::typeof_annotation(reason.dupe(), l.dupe(), None);
                Type::new(TypeInner::DefT(
                    reason,
                    DefT::new(DefTInner::TypeT(TypeTKind::ImportTypeofKind, typeof_t)),
                ))
            }
        }
    }
}

pub mod cjs_require_t_kit {
    use std::rc::Rc;

    use dupe::Dupe;
    use flow_aloc::ALoc;
    use flow_common::flow_symbol::Symbol;
    use flow_common::polarity::Polarity;
    use flow_common::reason::Name;
    use flow_common::reason::Reason;
    use flow_typing_context::Context;
    use flow_typing_flow_js_env::FlowJsEnv;
    use flow_typing_type::type_::FieldData;
    use flow_typing_type::type_::ModuleType;
    use flow_typing_type::type_::ModuleTypeInner;
    use flow_typing_type::type_::NamedSymbol;
    use flow_typing_type::type_::NamespaceType;
    use flow_typing_type::type_::ObjKind;
    use flow_typing_type::type_::ObjLiteral;
    use flow_typing_type::type_::Property;
    use flow_typing_type::type_::PropertyInner;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::TypeStrictnessKind;
    use flow_typing_type::type_::properties::PropertiesMap;
    use flow_typing_type::type_util;

    use super::FlowJsException;
    use super::check_nonstrict_import;
    use super::lookup_builtin_typeapp_with_env;

    // require('SomeModule')
    pub fn on_module_t<'cx>(
        cx: &mut Context<'cx>,
        reason: Reason,
        module_symbol: Symbol,
        is_strict: bool,
        strictness_kind: TypeStrictnessKind,
        standard_cjs_esm_interop: bool,
        module_: &ModuleType,
    ) -> Result<(Type, ALoc), FlowJsException> {
        let env = &FlowJsEnv::entry();
        let ModuleTypeInner {
            module_reason,
            module_export_types: exports,
            module_is_strict: imported_is_strict,
            module_available_platforms: _ignored_todo,
        } = &**module_;
        check_nonstrict_import(cx, env, is_strict, *imported_is_strict, &reason)?;
        Ok(match &exports.cjs_export {
            Some(cjs) if !cjs.synthetic => {
                let def_loc = match &cjs.def_loc {
                    None => type_util::loc_of_t(&cjs.type_).dupe(),
                    Some(l) => l.dupe(),
                };
                (cjs.type_.dupe(), def_loc)
            }
            Some(_) | None => {
                let value_exports_tmap = cx.find_exports(exports.value_exports_tmap);
                let type_exports_tmap = cx.find_exports(exports.type_exports_tmap);
                let type_only_value_exports_tmap =
                    cx.find_exports(exports.type_only_value_exports_tmap);

                // Convert ES module's named exports to an object
                let mk_exports_namespace = |cx: &mut Context<'cx>| {
                    let proto = Type::new(TypeInner::ObjProtoT(reason.dupe()));

                    let named_symbol_to_field = |ns: &NamedSymbol| -> PropertyInner {
                        let (type_, optional) = (ns.type_.dupe(), ns.optional);
                        PropertyInner::Field(FieldData {
                            extra_locs:
                                flow_typing_type::type_::FieldExtraLocs::of_preferred_def_locs(
                                    ns.preferred_def_locs.clone(),
                                ),
                            key_loc: ns.name_loc.dupe(),
                            type_,
                            polarity: Polarity::Positive,
                            optional,
                        })
                    };

                    let value_props: PropertiesMap = value_exports_tmap
                        .iter()
                        .map(|(k, v)| (k.dupe(), Property::new(named_symbol_to_field(v))))
                        .collect();
                    let type_props: PropertiesMap = type_exports_tmap
                        .iter()
                        .map(|(k, v)| (k.dupe(), Property::new(named_symbol_to_field(v))))
                        .collect();
                    let type_only_value_props: PropertiesMap = type_only_value_exports_tmap
                        .iter()
                        .filter(|(k, _)| !value_exports_tmap.contains_key(k))
                        .map(|(k, v)| (k.dupe(), Property::new(named_symbol_to_field(v))))
                        .collect();
                    let values_type = crate::obj_type::mk_with_proto_and_strictness(
                        cx,
                        reason.dupe(),
                        ObjKind::Exact,
                        None,
                        Some(value_props),
                        None,
                        proto,
                        strictness_kind,
                        ObjLiteral::NonLiteral,
                    );
                    let types_tmap = cx.generate_property_map(type_props);
                    let type_only_values_tmap = cx.generate_property_map(type_only_value_props);
                    Type::new(TypeInner::NamespaceT(Rc::new(NamespaceType {
                        namespace_symbol: module_symbol.dupe(),
                        values_type,
                        types_tmap,
                        type_only_values_tmap,
                    })))
                };

                let t = if standard_cjs_esm_interop {
                    let exports_namespace = mk_exports_namespace(cx);
                    lookup_builtin_typeapp_with_env(
                        cx,
                        env,
                        reason.dupe(),
                        "$Flow$EsmModuleMarkerWrapperInModuleRef",
                        vec![exports_namespace],
                        strictness_kind,
                    )
                } else {
                    // Use default export if option is enabled and module is not lib
                    let automatic_require_default =
                        cx.automatic_require_default() && !cx.is_lib_reason(module_reason);
                    if automatic_require_default {
                        match value_exports_tmap.get(&Name::new("default")) {
                            Some(ns) => ns.value_t(),
                            _ => mk_exports_namespace(cx),
                        }
                    } else {
                        mk_exports_namespace(cx)
                    }
                };

                let def_loc_of_export = |ns: &NamedSymbol| -> ALoc {
                    match &ns.preferred_def_locs {
                        Some(l) => l.first().dupe(),
                        None => match &ns.name_loc {
                            Some(l) => l.dupe(),
                            None => type_util::loc_of_t(&ns.type_).dupe(),
                        },
                    }
                };
                let def_loc = match value_exports_tmap.get(&Name::new("default")) {
                    Some(e) => def_loc_of_export(e),
                    None => {
                        match value_exports_tmap
                            .iter()
                            .fold(None, |acc, (_, e)| match acc {
                                None => Some(def_loc_of_export(e)),
                                Some(acc) => {
                                    let def_loc = def_loc_of_export(e);
                                    if acc.cmp(&def_loc) == std::cmp::Ordering::Less {
                                        Some(acc)
                                    } else {
                                        Some(def_loc)
                                    }
                                }
                            }) {
                            Some(l) => l,
                            None => module_reason.loc().dupe(),
                        }
                    }
                };
                (t, def_loc)
            }
        })
    }
}

// import * as X from 'SomeModule';
pub mod import_module_ns_t_kit {
    use dupe::Dupe;
    use flow_common::polarity::Polarity;
    use flow_common::reason::Name;
    use flow_common::reason::Reason;
    use flow_typing_context::Context;
    use flow_typing_flow_js_env::FlowJsEnv;
    use flow_typing_type::type_::AnySource;
    use flow_typing_type::type_::DictType;
    use flow_typing_type::type_::FieldData;
    use flow_typing_type::type_::ModuleType;
    use flow_typing_type::type_::ModuleTypeInner;
    use flow_typing_type::type_::NamedSymbol;
    use flow_typing_type::type_::ObjKind;
    use flow_typing_type::type_::ObjLiteral;
    use flow_typing_type::type_::Property;
    use flow_typing_type::type_::PropertyInner;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::TypeStrictnessKind;
    use flow_typing_type::type_::properties;
    use flow_typing_type::type_::str_module_t;
    use flow_typing_type::type_util;

    use super::FlowJsException;
    use super::check_nonstrict_import;
    use crate::obj_type;

    /// The parts of the namespace of a module, without its symbol.
    pub struct ModuleNamespaceParts {
        pub values_type: Type,
        pub types_tmap: properties::Id,
        pub type_only_values_tmap: properties::Id,
    }

    pub fn module_namespace_parts<'cx>(
        cx: &mut Context<'cx>,
        is_common_interface_module: bool,
        reason_op: Reason,
        strictness_kind: TypeStrictnessKind,
        module_: &ModuleType,
    ) -> ModuleNamespaceParts {
        let ModuleTypeInner {
            module_reason,
            module_export_types: exports,
            module_is_strict: _,
            module_available_platforms: _ignored_todo,
        } = &**module_;

        let reason = module_reason
            .dupe()
            .replace_desc(reason_op.desc(true).cloned());

        let value_exports_tmap = cx.find_exports(exports.value_exports_tmap);
        let type_exports_tmap = cx.find_exports(exports.type_exports_tmap);
        let type_only_value_exports_tmap = cx.find_exports(exports.type_only_value_exports_tmap);

        // Prefer [type_for_extends] (the raw, un-canonicalized exporter-side
        // type) when present, so polymorphic [this] survives the trip through
        // a namespace synthesized for [import * as NS from ...]. Downstream
        // [extends NS.X] / [implements NS.X] consumers go through
        // [Annot_GetTypeFromNamespaceT] which reads [types_tmap] first and
        // falls back to [GetPropT] on the values object — both paths need the
        // raw form to detect the (optionally PolyT-wrapped)
        // [ClassT(ThisInstanceT(..))] shape and rebind [this]. When
        // [type_for_extends] is [None] (the common case)
        // we keep [type_] unchanged, matching the prior behavior.
        let named_symbol_to_field = |ns: &NamedSymbol| -> Property {
            let (type_, optional) = match &ns.type_for_extends {
                Some(t) => (t.clone(), false),
                None => (ns.type_.dupe(), ns.optional),
            };
            Property::new(PropertyInner::Field(FieldData {
                extra_locs: flow_typing_type::type_::FieldExtraLocs::of_preferred_def_locs(
                    ns.preferred_def_locs.clone(),
                ),
                key_loc: ns.name_loc.dupe(),
                type_,
                polarity: Polarity::Positive,
                optional,
            }))
        };
        let default_entry = if !cx.facebook_module_interop() {
            exports
                .cjs_export
                .as_ref()
                .filter(|cjs| !cjs.synthetic)
                .map(|cjs| {
                    let key_loc = Some(match &cjs.def_loc {
                        None => type_util::loc_of_t(&cjs.type_).dupe(),
                        Some(l) => l.dupe(),
                    });
                    let p = Property::new(PropertyInner::Field(FieldData {
                        extra_locs: None,
                        key_loc,
                        type_: cjs.type_.dupe(),
                        polarity: Polarity::Positive,
                        optional: false,
                    }));
                    (Name::new("default"), p)
                })
        } else {
            None
        };
        let value_props: properties::PropertiesMap = value_exports_tmap
            .iter()
            .map(|(name, ns)| (name.dupe(), named_symbol_to_field(ns)))
            .chain(default_entry)
            .collect();
        let type_props: properties::PropertiesMap = type_exports_tmap
            .iter()
            .map(|(name, ns)| (name.dupe(), named_symbol_to_field(ns)))
            .collect();
        let type_only_value_props: properties::PropertiesMap = type_only_value_exports_tmap
            .iter()
            .filter(|(name, _)| !value_exports_tmap.contains_key(name))
            .map(|(name, ns)| (name.dupe(), named_symbol_to_field(ns)))
            .collect();
        let obj_kind = if exports.has_every_named_export {
            ObjKind::indexed(DictType {
                key: str_module_t::why(reason.dupe()),
                value: Type::new(TypeInner::AnyT(reason.dupe(), AnySource::Untyped)),
                dict_name: None,
                dict_polarity: Polarity::Neutral,
                entry_loc: None,
            })
        } else if is_common_interface_module {
            ObjKind::Inexact
        } else {
            ObjKind::Exact
        };
        let proto = Type::new(TypeInner::ObjProtoT(reason.dupe()));
        let values_type = obj_type::mk_with_proto_and_strictness(
            cx,
            reason.dupe(),
            obj_kind,
            None,
            Some(value_props),
            None,
            proto,
            strictness_kind,
            ObjLiteral::NonLiteral,
        );
        let types_tmap = cx.generate_property_map(type_props);
        let type_only_values_tmap = cx.generate_property_map(type_only_value_props);
        ModuleNamespaceParts {
            values_type,
            types_tmap,
            type_only_values_tmap,
        }
    }

    pub fn on_module_t<'cx>(
        cx: &mut Context<'cx>,
        is_common_interface_module: bool,
        reason_op: Reason,
        is_strict: bool,
        strictness_kind: TypeStrictnessKind,
        module_: &ModuleType,
    ) -> Result<ModuleNamespaceParts, FlowJsException> {
        let env = &FlowJsEnv::entry();
        if !is_common_interface_module {
            check_nonstrict_import(cx, env, is_strict, module_.module_is_strict, &reason_op)?;
        }
        Ok(module_namespace_parts(
            cx,
            is_common_interface_module,
            reason_op,
            strictness_kind,
            module_,
        ))
    }
}

pub mod import_default_t_kit {
    use std::rc::Rc;

    use dupe::Dupe;
    use flow_aloc::ALoc;
    use flow_common::flow_import_specifier::Userland;
    use flow_common::reason::Name;
    use flow_common::reason::Reason;
    use flow_common_utils::utils_js::typo_suggestion;
    use flow_data_structure_wrapper::smol_str::FlowSmolStr;
    use flow_typing_context::Context;
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_flow_js_env::FlowJsEnv;
    use flow_typing_type::type_::AnySource;
    use flow_typing_type::type_::ImportKind;
    use flow_typing_type::type_::ModuleType;
    use flow_typing_type::type_::ModuleTypeInner;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_util;

    use super::ConcretizeForImportsExportsFn;
    use super::FlowJsException;
    use super::add_output_with_env;
    use super::check_nonstrict_import;
    use super::import_typeof_t_kit;

    pub fn on_module_t<'cx>(
        cx: &mut Context<'cx>,
        with_concretized_type: &dyn Fn(
            &mut Context<'cx>,
            Reason,
            ConcretizeForImportsExportsFn,
            Type,
        ) -> Type,
        reason: Reason,
        import_kind: ImportKind,
        local_name: &str,
        module_name: Userland,
        is_strict: bool,
        module_: &ModuleType,
    ) -> Result<(Option<ALoc>, Type), FlowJsException> {
        on_module_t_with_env(
            cx,
            &FlowJsEnv::entry(),
            with_concretized_type,
            reason,
            import_kind,
            local_name,
            module_name,
            is_strict,
            module_,
        )
    }

    // import [type] X from 'SomeModule';
    pub fn on_module_t_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        with_concretized_type: &dyn Fn(
            &mut Context<'cx>,
            Reason,
            ConcretizeForImportsExportsFn,
            Type,
        ) -> Type,
        reason: Reason,
        import_kind: ImportKind,
        local_name: &str,
        module_name: Userland,
        is_strict: bool,
        module_: &ModuleType,
    ) -> Result<(Option<ALoc>, Type), FlowJsException> {
        let ModuleTypeInner {
            module_reason,
            module_export_types: exports,
            module_is_strict: imported_is_strict,
            module_available_platforms: _ignored_todo,
        } = &**module_;
        check_nonstrict_import(cx, env, is_strict, *imported_is_strict, &reason)?;

        let (loc_opt, export_t) = match &exports.cjs_export {
            Some(cjs) => {
                let def_loc = Some(match &cjs.def_loc {
                    None => type_util::loc_of_t(&cjs.type_).dupe(),
                    Some(l) => l.dupe(),
                });
                (def_loc, cjs.type_.dupe())
            }
            None => {
                let exports_tmap = cx.find_exports(exports.value_exports_tmap);
                match exports_tmap.get(&Name::new("default")) {
                    Some(ns) => (ns.name_loc.dupe(), ns.value_t()),
                    None => {
                        // A common error while using `import` syntax is to forget or
                        // misunderstand the difference between `import foo from ...`
                        // and `import {foo} from ...`. The former means to import the
                        // default export to a local var called "foo", and the latter
                        // means to import a named export called "foo" to a local var
                        // called "foo".
                        //
                        // To help guide users here, if we notice that the module being
                        // imported from has no default export (but it does have a named
                        // export that fuzzy-matches the local name specified), we offer
                        // that up as a possible "did you mean?" suggestion.
                        //
                        // TODO consider filtering these to OrdinaryNames only
                        let known_exports: Vec<&FlowSmolStr> = exports_tmap
                            .keys()
                            .filter_map(|n| n.as_smol_str_opt())
                            .collect();
                        let suggestion = typo_suggestion(&known_exports, local_name);
                        add_output_with_env(
                            cx,
                            env,
                            ErrorMessage::ENoDefaultExport(Box::new((
                                reason.loc().dupe(),
                                module_name.dupe(),
                                suggestion,
                            ))),
                        )?;
                        (
                            None,
                            Type::new(TypeInner::AnyT(
                                module_reason.dupe(),
                                AnySource::AnyError(None),
                            )),
                        )
                    }
                }
            }
        };

        match import_kind {
            ImportKind::ImportTypeof => {
                let cx_id = cx.id();
                let t = with_concretized_type(
                    cx,
                    reason.dupe(),
                    Rc::new(move |cx: &mut Context<'_>, t: Type| {
                        import_typeof_t_kit::on_concrete_type(
                            &mut cx.switch_to(cx_id),
                            reason.dupe(),
                            "default",
                            &t,
                        )
                    }),
                    export_t,
                );
                Ok((loc_opt, t))
            }
            ImportKind::ImportValue | ImportKind::ImportType => Ok((loc_opt, export_t)),
        }
    }

    pub fn on_module_t_for_extends<'cx>(
        cx: &mut Context<'cx>,
        reason: Reason,
        _import_kind: ImportKind,
        _local_name: &str,
        _module_name: Userland,
        is_strict: bool,
        module_: &ModuleType,
    ) -> Result<(Option<ALoc>, Type), FlowJsException> {
        let env = &FlowJsEnv::entry();
        let ModuleTypeInner {
            module_reason,
            module_export_types: exports,
            module_is_strict: imported_is_strict,
            module_available_platforms: _ignored_todo,
        } = &**module_;
        check_nonstrict_import(cx, env, is_strict, *imported_is_strict, &reason)?;

        match &exports.cjs_export {
            Some(cjs) => {
                let def_loc = Some(match &cjs.def_loc {
                    None => type_util::loc_of_t(&cjs.type_).dupe(),
                    Some(l) => l.dupe(),
                });
                Ok((def_loc, cjs.type_.dupe()))
            }
            None => {
                let exports_tmap = cx.find_exports(exports.value_exports_tmap);
                match exports_tmap.get(&Name::new("default")) {
                    Some(ns) => {
                        let t = ns
                            .type_for_extends
                            .as_ref()
                            .map(|t| t.dupe())
                            .unwrap_or_else(|| ns.value_t());
                        Ok((ns.name_loc.dupe(), t))
                    }
                    None => Ok((
                        None,
                        Type::new(TypeInner::AnyT(
                            module_reason.dupe(),
                            AnySource::AnyError(None),
                        )),
                    )),
                }
            }
        }
    }
}

pub mod import_named_t_kit {
    use std::rc::Rc;

    use dupe::Dupe;
    use flow_aloc::ALoc;
    use flow_common::flow_import_specifier::Userland;
    use flow_common::reason::Name;
    use flow_common::reason::Reason;
    use flow_common_utils::utils_js::typo_suggestion;
    use flow_data_structure_wrapper::smol_str::FlowSmolStr;
    use flow_typing_context::Context;
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_flow_js_env::FlowJsEnv;
    use flow_typing_type::type_::AnySource;
    use flow_typing_type::type_::ImportKind;
    use flow_typing_type::type_::ModuleType;
    use flow_typing_type::type_::ModuleTypeInner;
    use flow_typing_type::type_::NamedSymbol;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::TypeStrictnessKind;
    use flow_typing_type::type_::exports;
    use flow_typing_type::type_util;

    use super::ConcretizeForImportsExportsFn;
    use super::FlowJsException;
    use super::add_output_with_env;
    use super::check_nonstrict_import;
    use super::import_type_t_kit;
    use super::import_typeof_t_kit;

    /// The value of the named export `name`, which `typeof` reads: the value export, else a value
    /// re-exported for type-only use.
    pub fn find_value_export<'a>(
        value_exports: &'a exports::T,
        type_only_value_exports: &'a exports::T,
        name: &Name,
    ) -> Option<&'a NamedSymbol> {
        value_exports
            .get(name)
            .or_else(|| type_only_value_exports.get(name))
    }

    /// The named export `name` that an import of `import_kind` reads. A value import reads the
    /// value export. `import type` reads the type export, else the value. `import typeof` reads
    /// the value, else the type export, which it requires to be a class or an enum.
    fn find_named_export<'a>(
        value_exports: &'a exports::T,
        type_exports: &'a exports::T,
        type_only_value_exports: &'a exports::T,
        import_kind: ImportKind,
        name: &Name,
    ) -> Option<&'a NamedSymbol> {
        let value = || find_value_export(value_exports, type_only_value_exports, name);
        match import_kind {
            ImportKind::ImportValue => value_exports.get(name),
            ImportKind::ImportType => type_exports.get(name).or_else(value),
            ImportKind::ImportTypeof => value().or_else(|| type_exports.get(name)),
        }
    }

    pub fn on_module_t<'cx>(
        cx: &mut Context<'cx>,
        with_concretized_type: &dyn Fn(
            &mut Context<'cx>,
            Reason,
            ConcretizeForImportsExportsFn,
            Type,
        ) -> Type,
        reason: Reason,
        import_kind: ImportKind,
        export_name: &FlowSmolStr,
        module_name: Userland,
        is_strict: bool,
        strictness_kind: TypeStrictnessKind,
        module_: &ModuleType,
    ) -> Result<(Option<ALoc>, Type), FlowJsException> {
        on_module_t_with_env(
            cx,
            &FlowJsEnv::entry(),
            with_concretized_type,
            reason,
            import_kind,
            export_name,
            module_name,
            is_strict,
            strictness_kind,
            module_,
        )
    }

    pub fn on_module_t_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        with_concretized_type: &dyn Fn(
            &mut Context<'cx>,
            Reason,
            ConcretizeForImportsExportsFn,
            Type,
        ) -> Type,
        reason: Reason,
        import_kind: ImportKind,
        export_name: &FlowSmolStr,
        module_name: Userland,
        is_strict: bool,
        strictness_kind: TypeStrictnessKind,
        module_: &ModuleType,
    ) -> Result<(Option<ALoc>, Type), FlowJsException> {
        let ModuleTypeInner {
            module_reason: _,
            module_export_types: exports,
            module_is_strict: imported_is_strict,
            module_available_platforms: _ignored_todo,
        } = &**module_;

        check_nonstrict_import(cx, env, is_strict, *imported_is_strict, &reason)?;

        // When importing from a CommonJS module, we shadow any potential named
        // exports called "default" with a pointer to the raw `module.exports`
        // object
        let mut value_exports_tmap = cx.find_exports(exports.value_exports_tmap);
        if let Some(cjs) = &exports.cjs_export {
            let name_loc = Some(match &cjs.def_loc {
                None => type_util::loc_of_t(&cjs.type_).dupe(),
                Some(l) => l.dupe(),
            });
            value_exports_tmap.insert(
                Name::new("default"),
                NamedSymbol::new(name_loc, None, cjs.type_.dupe(), None),
            );
        }
        let type_exports_tmap = cx.find_exports(exports.type_exports_tmap);
        let type_only_value_exports_tmap = cx.find_exports(exports.type_only_value_exports_tmap);
        let has_every_named_export = exports.has_every_named_export;

        let export_name_key = Name::new(export_name.dupe());
        let exported_symbol_opt = find_named_export(
            &value_exports_tmap,
            &type_exports_tmap,
            &type_only_value_exports_tmap,
            import_kind,
            &export_name_key,
        );

        match (&import_kind, exported_symbol_opt) {
            (ImportKind::ImportType, Some(ns))
                if type_exports_tmap.contains_key(&export_name_key) =>
            {
                let cx_id = cx.id();
                let export_name = export_name.dupe();
                let t = with_concretized_type(
                    cx,
                    reason.dupe(),
                    Rc::new(move |cx: &mut Context<'_>, t: Type| {
                        import_type_t_kit::on_concrete_type(
                            &mut cx.switch_to(cx_id),
                            reason.dupe(),
                            export_name.as_str(),
                            t,
                        )
                    }),
                    ns.value_t(),
                );
                Ok((ns.name_loc.dupe(), t))
            }
            (ImportKind::ImportType, None) if has_every_named_export => {
                let cx_id = cx.id();
                let export_name = export_name.dupe();
                let any_reason = reason.dupe();
                let t = with_concretized_type(
                    cx,
                    reason.dupe(),
                    Rc::new(move |cx: &mut Context<'_>, t: Type| {
                        import_type_t_kit::on_concrete_type(
                            &mut cx.switch_to(cx_id),
                            reason.dupe(),
                            export_name.as_str(),
                            t,
                        )
                    }),
                    Type::new(TypeInner::AnyT(any_reason, AnySource::Untyped)),
                );
                Ok((None, t))
            }
            (ImportKind::ImportTypeof, Some(ns)) => {
                let cx_id = cx.id();
                let export_name = export_name.dupe();
                let t = with_concretized_type(
                    cx,
                    reason.dupe(),
                    Rc::new(move |cx: &mut Context<'_>, t: Type| {
                        import_typeof_t_kit::on_concrete_type(
                            &mut cx.switch_to(cx_id),
                            reason.dupe(),
                            export_name.as_str(),
                            &t,
                        )
                    }),
                    ns.value_t(),
                );
                Ok((ns.name_loc.dupe(), t))
            }
            (ImportKind::ImportTypeof, None) if has_every_named_export => {
                let cx_id = cx.id();
                let export_name = export_name.dupe();
                let any_reason = reason.dupe();
                let t = with_concretized_type(
                    cx,
                    reason.dupe(),
                    Rc::new(move |cx: &mut Context<'_>, t: Type| {
                        import_typeof_t_kit::on_concrete_type(
                            &mut cx.switch_to(cx_id),
                            reason.dupe(),
                            export_name.as_str(),
                            &t,
                        )
                    }),
                    Type::new(TypeInner::AnyT(any_reason, AnySource::Untyped)),
                );
                Ok((None, t))
            }
            // A value export keeps every meaning, so `import type` binds it as `import` does.
            (ImportKind::ImportValue | ImportKind::ImportType, Some(ns)) => {
                Ok((ns.name_loc.dupe(), ns.value_t()))
            }
            (ImportKind::ImportValue, None) if has_every_named_export => {
                let t = Type::new(TypeInner::AnyT(reason, AnySource::Untyped));
                Ok((None, t))
            }
            (ImportKind::ImportValue, None)
                if type_exports_tmap.contains_key(&export_name_key)
                    || type_only_value_exports_tmap.contains_key(&export_name_key) =>
            {
                if strictness_kind.is_typescript_loose() {
                    match type_exports_tmap.get(&export_name_key) {
                        Some(ns) => {
                            let cx_id = cx.id();
                            let export_name = export_name.dupe();
                            let t = with_concretized_type(
                                cx,
                                reason.dupe(),
                                Rc::new(move |cx: &mut Context<'_>, t: Type| {
                                    import_type_t_kit::on_concrete_type(
                                        &mut cx.switch_to(cx_id),
                                        reason.dupe(),
                                        export_name.as_str(),
                                        t,
                                    )
                                }),
                                ns.value_t(),
                            );
                            Ok((ns.name_loc.dupe(), t))
                        }
                        // The import names the value, as `import type` does.
                        None => {
                            let ns = type_only_value_exports_tmap
                                .get(&export_name_key)
                                .expect("checked above");
                            Ok((ns.name_loc.dupe(), ns.value_t()))
                        }
                    }
                } else {
                    add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EImportTypeAsValue(Box::new((
                            reason.loc().dupe(),
                            FlowSmolStr::new(export_name),
                        ))),
                    )?;
                    Ok((
                        None,
                        Type::new(TypeInner::AnyT(reason, AnySource::AnyError(None))),
                    ))
                }
            }
            (_, None) => {
                let synthetic_default =
                    exports.cjs_export.as_ref().is_some_and(|cjs| cjs.synthetic);
                let combined_exports: exports::T = match import_kind {
                    ImportKind::ImportValue => value_exports_tmap,
                    ImportKind::ImportType | ImportKind::ImportTypeof => {
                        let mut combined = value_exports_tmap;
                        for (k, v) in type_exports_tmap
                            .iter()
                            .chain(type_only_value_exports_tmap.iter())
                        {
                            combined.entry_or_insert(k.dupe(), v.clone());
                        }
                        combined
                    }
                };
                let combined_exports = if synthetic_default {
                    combined_exports.without_default()
                } else {
                    combined_exports
                };
                let num_exports = combined_exports.len();
                let has_default_export = combined_exports.contains_key(&Name::new("default"));
                let msg = if num_exports == 1 && has_default_export {
                    ErrorMessage::EOnlyDefaultExport(Box::new((
                        reason.loc().dupe(),
                        module_name.dupe(),
                        FlowSmolStr::new(export_name),
                    )))
                } else {
                    // TODO consider filtering to OrdinaryNames only
                    let known_exports: Vec<&FlowSmolStr> = combined_exports
                        .keys()
                        .filter_map(|n| n.as_smol_str_opt())
                        .collect();
                    let suggestion = typo_suggestion(&known_exports, export_name);
                    ErrorMessage::ENoNamedExport(Box::new((
                        reason.loc().dupe(),
                        module_name.dupe(),
                        FlowSmolStr::new(export_name),
                        suggestion,
                    )))
                };
                add_output_with_env(cx, env, msg)?;
                Ok((
                    None,
                    Type::new(TypeInner::AnyT(reason, AnySource::AnyError(None))),
                ))
            }
        }
    }

    pub fn on_module_t_for_extends<'cx>(
        cx: &mut Context<'cx>,
        reason: Reason,
        import_kind: ImportKind,
        export_name: &FlowSmolStr,
        _module_name: Userland,
        is_strict: bool,
        strictness_kind: TypeStrictnessKind,
        module_: &ModuleType,
    ) -> Result<(Option<ALoc>, Type), FlowJsException> {
        let ModuleTypeInner {
            module_reason: _,
            module_export_types: exports,
            module_is_strict: imported_is_strict,
            module_available_platforms: _ignored_todo,
        } = &**module_;

        check_nonstrict_import(
            cx,
            &FlowJsEnv::entry(),
            is_strict,
            *imported_is_strict,
            &reason,
        )?;

        let mut value_exports_tmap = cx.find_exports(exports.value_exports_tmap);
        if let Some(cjs) = &exports.cjs_export {
            let name_loc = Some(match &cjs.def_loc {
                None => type_util::loc_of_t(&cjs.type_).dupe(),
                Some(l) => l.dupe(),
            });
            value_exports_tmap.insert(
                Name::new("default"),
                NamedSymbol::new(name_loc, None, cjs.type_.dupe(), None),
            );
        }
        let type_exports_tmap = cx.find_exports(exports.type_exports_tmap);
        let type_only_value_exports_tmap = cx.find_exports(exports.type_only_value_exports_tmap);
        let has_every_named_export = exports.has_every_named_export;

        let export_name_key = Name::new(export_name.dupe());
        let exported_symbol_opt = find_named_export(
            &value_exports_tmap,
            &type_exports_tmap,
            &type_only_value_exports_tmap,
            import_kind,
            &export_name_key,
        );

        match exported_symbol_opt {
            Some(ns) => {
                let t = ns
                    .type_for_extends
                    .as_ref()
                    .map(|t| t.dupe())
                    .unwrap_or_else(|| ns.value_t());
                Ok((ns.name_loc.dupe(), t))
            }
            None => match import_kind {
                ImportKind::ImportValue if strictness_kind.is_typescript_loose() => {
                    match type_exports_tmap
                        .get(&export_name_key)
                        .or_else(|| type_only_value_exports_tmap.get(&export_name_key))
                    {
                        Some(ns) => {
                            let t = ns
                                .type_for_extends
                                .as_ref()
                                .map(|t| t.dupe())
                                .unwrap_or_else(|| ns.value_t());
                            Ok((ns.name_loc.dupe(), t))
                        }
                        None if has_every_named_export => {
                            Ok((None, Type::new(TypeInner::AnyT(reason, AnySource::Untyped))))
                        }
                        None => Ok((
                            None,
                            Type::new(TypeInner::AnyT(reason, AnySource::AnyError(None))),
                        )),
                    }
                }
                _ if has_every_named_export => {
                    Ok((None, Type::new(TypeInner::AnyT(reason, AnySource::Untyped))))
                }
                _ => Ok((
                    None,
                    Type::new(TypeInner::AnyT(reason, AnySource::AnyError(None))),
                )),
            },
        }
    }
}

// **************************************************************************
// * Module exports                                                         *
// *                                                                        *
// * Flow supports both CommonJS and standard ES modules as well as some    *
// * interoperability semantics for communicating between the two module    *
// * systems in both directions.                                            *
// *                                                                        *
// * In order to support both systems at once, Flow abstracts the notion of *
// * module exports by storing a type map for each of the exports of a      *
// * given module, and for each module there is a ModuleT that maintains    *
// * this type map. The exported types are then considered immutable once   *
// * the module has finished inference.                                     *
// *                                                                        *
// * When a type is set for the CommonJS exports value, we store it         *
// * separately from the normal named exports tmap that ES exports are      *
// * stored within. This allows us to distinguish CommonJS modules from ES  *
// * modules when interpreting an ES import statement -- which is important *
// * because ES ModuleNamespace objects built from CommonJS exports are a   *
// * little bit magic.                                                      *
// *                                                                        *
// * For example: If a CommonJS module exports an object, we will extract   *
// * each of the properties of that object and consider them as "named"     *
// * exports for the purposes of an import statement elsewhere:             *
// *                                                                        *
// *   // CJSModule.js                                                      *
// *   module.exports = {                                                   *
// *     someNumber: 42                                                     *
// *   };                                                                   *
// *                                                                        *
// *   // ESModule.js                                                       *
// *   import {someNumber} from "CJSModule";                                *
// *   var a: number = someNumber;                                          *
// *                                                                        *
// * We also map CommonJS export values to the "default" export for         *
// * purposes of import statements in other modules:                        *
// *                                                                        *
// *   // CJSModule.js                                                      *
// *   module.exports = {                                                   *
// *     someNumber: 42                                                     *
// *   };                                                                   *
// *                                                                        *
// *   // ESModule.js                                                       *
// *   import CJSDefaultExport from "CJSModule";                            *
// *   var a: number = CJSDefaultExport.someNumber;                         *
// *                                                                        *
// * Note that the ModuleT type is not intended to be surfaced to any       *
// * userland-visible constructs. Instead it's meant as an internal         *
// * construct that is only *mapped* to/from userland constructs (such as a *
// * CommonJS exports object or an ES ModuleNamespace object).              *
// **************************************************************************

/* In the following rules, ModuleT appears in two contexts: as imported
modules, and as modules to be exported.

As a module to be exported, ModuleT denotes a "growing" module. In this
form, its contents may change: e.g., its named exports may be
extended. Conversely, the rules that drive this growing phase can expect
to work only on ModuleT. In particular, modules that are not @flow never
hit growing rules: they are modeled as `any`.

On the other hand, as an imported module, ModuleT denotes a "fully
formed" module. The rules hit by such a module don't grow it: they just
take it apart and read it. The same rules could also be hit by modules
that are not @flow, so the rules have to deal with `any`. */

// util that grows a module by adding named exports from a given map
pub mod export_named_t_kit {
    use dupe::Dupe;
    use flow_common::reason::Name;
    use flow_typing_context::Context;
    use flow_typing_type::type_::ExportKind;
    use flow_typing_type::type_::ModuleType;
    use flow_typing_type::type_::NamedSymbol;
    use flow_typing_type::type_::exports;

    pub fn mod_module_t<'cx>(
        cx: &mut Context<'cx>,
        value_tmap: exports::T,
        type_tmap: exports::T,
        export_kind: ExportKind,
        module_: &ModuleType,
    ) {
        let exports = &module_.module_export_types;
        add_exports(cx, export_kind, exports.value_exports_tmap, value_tmap);
        add_exports(cx, export_kind, exports.type_exports_tmap, type_tmap);
    }

    /// Adds `new_exports` to the export map `exports_tmap` of a module.
    pub fn add_exports<'cx>(
        cx: &mut Context<'cx>,
        export_kind: ExportKind,
        exports_tmap: exports::Id,
        new_exports: exports::T,
    ) {
        let add_export = |name: Name, export: NamedSymbol, mut acc: exports::T| -> exports::T {
            let export_prime = match &export_kind {
                ExportKind::DirectExport => export,
                ExportKind::ReExport => {
                    // Re-exports do not overwrite named exports from the local module.
                    acc.get(&name).cloned().unwrap_or(export)
                }
            };
            acc.insert(name, export_prime);
            acc
        };

        // Optimization: avoid O(N log N) individual inserts when possible
        let merge_exports = |existing: exports::T, new_exports: exports::T| -> exports::T {
            match &export_kind {
                ExportKind::DirectExport if existing.is_empty() => {
                    // Empty target + direct exports: just use the new map
                    new_exports
                }
                ExportKind::ReExport if existing.is_empty() => {
                    // Empty target + re-exports: just use the source map
                    new_exports
                }
                _ => {
                    let mut acc = existing;
                    for (name, export) in new_exports.iter() {
                        acc = add_export(name.dupe(), export.clone(), acc);
                    }
                    acc
                }
            }
        };

        let existing = cx.find_exports(exports_tmap);
        let exports = merge_exports(existing, new_exports);
        cx.add_export_map(exports_tmap, exports);
    }
}

pub mod assert_export_is_type_t_kit {
    use std::ops::Deref;

    use dupe::Dupe;
    use flow_aloc::ALoc;
    use flow_common::reason::Name;
    use flow_typing_context::Context;
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_flow_js_env::FlowJsEnv;
    use flow_typing_type::type_::AnySource;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::PolyTData;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_util::reason_of_t;

    use crate::flow_js_utils::FlowJsException;
    use crate::flow_js_utils::add_output_with_env;

    fn is_type(t: &Type) -> bool {
        match t.deref() {
            TypeInner::DefT(_, def_t) => match def_t.deref() {
                DefTInner::ClassT(_) | DefTInner::EnumObjectT { .. } | DefTInner::TypeT(_, _) => {
                    true
                }
                DefTInner::PolyT(deref!(PolyTData { t_out, .. })) => is_type(t_out),
                _ => false,
            },
            TypeInner::NamespaceT { .. } => true,
            TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => true,
            _ => false,
        }
    }

    pub fn on_concrete_type<'cx>(
        cx: &mut Context<'cx>,
        loc: ALoc,
        name: Name,
        l: Type,
    ) -> Result<Type, FlowJsException> {
        let env = &FlowJsEnv::entry();
        if is_type(&l) {
            Ok(l)
        } else {
            let reason = reason_of_t(&l).dupe();
            add_output_with_env(
                cx,
                env,
                ErrorMessage::EExportValueAsType(Box::new((loc, name))),
            )?;
            Ok(Type::new(TypeInner::AnyT(
                reason,
                AnySource::AnyError(None),
            )))
        }
    }
}

/// The values among `type_only_value_exports` that a star re-export into `target_module_type`
/// passes on for type-only use: a type the target already exports, its own or from a star
/// re-export copied before, hides a value of the same name from another module.
fn type_only_values_not_hidden<'cx>(
    cx: &mut Context<'cx>,
    target_module_type: &flow_typing_type::type_::ModuleType,
    type_only_value_exports: flow_typing_type::type_::exports::T,
) -> flow_typing_type::type_::exports::T {
    let target_type_exports =
        cx.find_exports(target_module_type.module_export_types.type_exports_tmap);
    type_only_value_exports
        .iter()
        .filter(|(name, _)| !target_type_exports.contains_key(name))
        .map(|(name, symbol)| (name.dupe(), symbol.clone()))
        .collect()
}

// Copy the named exports from a source module into a target module. Used
// to implement `export * from 'SomeModule'`, with the current module as
// the target and the imported module as the source.
pub mod copy_named_exports_t_kit {
    use flow_typing_context::Context;
    use flow_typing_type::type_::ExportKind;
    use flow_typing_type::type_::ModuleType;

    use super::export_named_t_kit;
    use super::type_only_values_not_hidden;

    pub fn mod_module_t<'cx>(
        cx: &mut Context<'cx>,
        target_module_type: &ModuleType,
        module_: &ModuleType,
        exclude_default: bool,
    ) {
        let source_exports = &module_.module_export_types;
        let value_exports = cx.find_exports(source_exports.value_exports_tmap);
        let type_exports = cx.find_exports(source_exports.type_exports_tmap);
        let type_only_value_exports = cx.find_exports(source_exports.type_only_value_exports_tmap);
        // Per the ECMAScript spec, `export * from 'x'` re-exports the named
        // exports of `x` but never its default export (GetExportedNames skips
        // "default"). Historically Flow forwarded the default too, matching a
        // now-fixed Metro runtime bug. When `export_star_excludes_default` is
        // set, drop "default" from `value_exports`; in `.d.ts` (`exclude_default`),
        // also drop "default" from `type_exports` and `type_only_value_exports`
        // to match TypeScript's `extendExportSymbols`.
        let value_exports = if cx.export_star_excludes_default() || exclude_default {
            value_exports.without_default()
        } else {
            value_exports
        };
        let (type_exports, type_only_value_exports) = if exclude_default {
            (
                type_exports.without_default(),
                type_only_value_exports.without_default(),
            )
        } else {
            (type_exports, type_only_value_exports)
        };
        let type_only_value_exports =
            type_only_values_not_hidden(cx, target_module_type, type_only_value_exports);
        export_named_t_kit::mod_module_t(
            cx,
            value_exports,
            type_exports,
            ExportKind::ReExport,
            target_module_type,
        );
        export_named_t_kit::add_exports(
            cx,
            ExportKind::ReExport,
            target_module_type
                .module_export_types
                .type_only_value_exports_tmap,
            type_only_value_exports,
        );
    }
}

// Copy the exports of a source module into a target module for type-only use. Used to implement
// `export type * from ...`. Type exports stay type exports. Value exports are not evaluated: they
// become values re-exported for type-only use, which importing sites read where they need the
// value.
pub mod copy_type_exports_t_kit {
    use dupe::Dupe;
    use flow_typing_context::Context;
    use flow_typing_type::type_::ExportKind;
    use flow_typing_type::type_::ModuleType;
    use flow_typing_type::type_::exports;

    use super::export_named_t_kit;
    use super::type_only_values_not_hidden;

    pub fn mod_module_t<'cx>(
        cx: &mut Context<'cx>,
        target_module_type: &ModuleType,
        module_: &ModuleType,
        exclude_default: bool,
    ) {
        let source_exports = &module_.module_export_types;
        let type_exports = cx.find_exports(source_exports.type_exports_tmap);
        let value_exports = cx.find_exports(source_exports.value_exports_tmap);
        let source_type_only_value_exports =
            cx.find_exports(source_exports.type_only_value_exports_tmap);
        // As `export *` does, leave out the default export from `value_exports`
        // under `export_star_excludes_default`, and from all three maps in `.d.ts`.
        let mut type_only_value_exports = if cx.export_star_excludes_default() || exclude_default {
            value_exports.without_default()
        } else {
            value_exports
        };
        let (type_exports, source_type_only_value_exports) = if exclude_default {
            (
                type_exports.without_default(),
                source_type_only_value_exports.without_default(),
            )
        } else {
            (type_exports, source_type_only_value_exports)
        };
        for (export_name, symbol) in source_type_only_value_exports.iter() {
            type_only_value_exports.entry_or_insert(export_name.dupe(), symbol.clone());
        }
        let type_only_value_exports =
            type_only_values_not_hidden(cx, target_module_type, type_only_value_exports);
        export_named_t_kit::mod_module_t(
            cx,
            exports::T::new(),
            type_exports,
            ExportKind::ReExport,
            target_module_type,
        );
        export_named_t_kit::add_exports(
            cx,
            ExportKind::ReExport,
            target_module_type
                .module_export_types
                .type_only_value_exports_tmap,
            type_only_value_exports,
        );
    }
}

/// A parameter of type `t` as a type-position read of it sees it, when `t` mentions any of the
/// type parameters `tparams` in scope where the parameter is bound: polymorphic over them, as a
/// parameter of a generic function signature is, so that the read can instantiate it with the
/// type parameters of the same names there and substituting those reaches `t`. Returns it and the
/// type parameters it is over, or `None` when `t` mentions none of them.
pub fn param_type_view<'cx>(
    cx: &mut Context<'cx>,
    t: &Type,
    tparams: &FlowOrdMap<SubstName, Type>,
) -> Option<(Type, Rc<[(SubstName, Type)]>)> {
    use flow_typing_type::type_::PolyTKind;
    use flow_typing_type::type_::TypeParamInner;
    use flow_typing_type::type_::mixed_t;
    use flow_typing_type::type_::poly;

    let mentioned: Vec<(SubstName, Type)> = crate::type_subst::free_var_finder(cx, None, t)
        .into_iter()
        .filter_map(|name| Some((name.dupe(), tparams.get(&name)?.dupe())))
        .collect();
    let poly_tparams = Vec1::try_from_vec(
        mentioned
            .iter()
            .map(|(name, generic)| {
                TypeParam::new(TypeParamInner {
                    reason: reason_of_t(generic).dupe(),
                    name: name.dupe(),
                    bound: mixed_t::why(reason_of_t(generic).dupe()),
                    polarity: None,
                    default: None,
                    is_this: false,
                    is_const: false,
                    recursive: false,
                })
            })
            .collect(),
    )
    .ok()?;
    let poly = type_util::poly_type(
        poly::Id::generate_id(),
        type_util::loc_of_t(t).dupe(),
        poly_tparams,
        t.dupe(),
        cx.type_strictness_kind(),
        PolyTKind::Regular,
    );
    // A walk of a type that reads the parameter stops at the type variable, so it visits the
    // parameter's type once however often it is read.
    let poly = flow_typing_tvar::mk_fully_resolved(cx, reason_of_t(t).dupe(), poly);
    Some((poly, mentioned.into()))
}

pub mod cjs_extract_named_exports_t_kit {
    use std::ops::Deref;

    use dupe::Dupe;
    use dupe::IterDupedExt;
    use flow_common::reason::Reason;
    use flow_typing_context::Context;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::ExportKind;
    use flow_typing_type::type_::ModuleType;
    use flow_typing_type::type_::ModuleTypeInner;
    use flow_typing_type::type_::NamedSymbol;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::exports;
    use flow_typing_type::type_::poly;
    use flow_typing_type::type_::properties;
    use flow_typing_type::type_util;
    use flow_utils_concurrency::job_error::JobError;

    use super::export_named_t_kit;
    use super::is_munged_prop_name;

    pub fn on_type<'cx, F>(
        cx: &mut Context<'cx>,
        concretize: &F,
        reason: Reason,
        local_module: ModuleType,
        t: Type,
    ) -> Result<ModuleType, JobError>
    where
        F: Fn(&mut Context<'_>, Type) -> Result<Type, JobError>,
    {
        let t = concretize(cx, t)?;
        match t.deref() {
            TypeInner::NamespaceT(ns) => {
                //   Copy props from the values part
                let module_type = on_type(
                    cx,
                    concretize,
                    reason.dupe(),
                    local_module,
                    ns.values_type.dupe(),
                )?;
                //   Copy type exports
                let type_props = cx.find_props(ns.types_tmap.dupe());
                let type_exports: exports::T =
                    type_props.extract_named_exports().into_iter().collect();
                export_named_t_kit::mod_module_t(
                    cx,
                    exports::T::new(),
                    type_exports,
                    ExportKind::DirectExport,
                    &module_type,
                );
                let type_only_value_props = cx.find_props(ns.type_only_values_tmap.dupe());
                let type_only_value_exports: exports::T = type_only_value_props
                    .extract_named_exports()
                    .into_iter()
                    .collect();
                export_named_t_kit::add_exports(
                    cx,
                    ExportKind::DirectExport,
                    module_type.module_export_types.type_only_value_exports_tmap,
                    type_only_value_exports,
                );
                Ok(module_type)
            }
            TypeInner::DefT(_, def)
                if let DefTInner::PolyT(poly) = def.deref()
                    && let TypeInner::DefT(_, inner_def) = poly.t_out.deref()
                    && matches!(inner_def.deref(), DefTInner::ClassT(_)) =>
            {
                let Some(statics) = type_util::statics(&poly.t_out) else {
                    return Ok(local_module);
                };
                let mut module_export_types = local_module.module_export_types.clone();
                module_export_types.value_exports_tmap = cx.make_export_map(exports::T::new());
                let extracted = on_type(
                    cx,
                    concretize,
                    reason,
                    ModuleType::new(ModuleTypeInner {
                        module_reason: local_module.module_reason.dupe(),
                        module_export_types,
                        module_is_strict: local_module.module_is_strict,
                        module_available_platforms: local_module.module_available_platforms.clone(),
                    }),
                    statics.dupe(),
                )?;
                // A static that mentions none of the class's type parameters, such as the class
                // itself as a member of a namespace merged with it, is not polymorphic in them.
                let bind = |cx: &mut Context<'cx>, t: &Type| {
                    let free = crate::type_subst::free_var_finder(cx, None, t);
                    if poly
                        .tparams
                        .iter()
                        .any(|tparam| free.contains(&tparam.name))
                    {
                        type_util::poly_type_of_tparam_list(
                            poly::Id::generate_id(),
                            poly.tparams_loc.dupe(),
                            poly.tparams.dupe(),
                            t.dupe(),
                            poly.strictness_kind,
                            poly.kind,
                        )
                    } else {
                        t.dupe()
                    }
                };
                let named = cx
                    .find_exports(extracted.module_export_types.value_exports_tmap)
                    .iter()
                    .map(|(name, symbol)| {
                        (
                            name.dupe(),
                            NamedSymbol::new(
                                symbol.name_loc.dupe(),
                                symbol.preferred_def_locs.clone(),
                                bind(cx, &symbol.type_),
                                symbol.type_for_extends.as_ref().map(|t| bind(cx, t)),
                            )
                            .with_optional(symbol.optional),
                        )
                    })
                    .collect();
                export_named_t_kit::mod_module_t(
                    cx,
                    named,
                    exports::T::new(),
                    ExportKind::DirectExport,
                    &local_module,
                );
                Ok(local_module)
            }
            TypeInner::DefT(_, def)
                if matches!(
                    def.deref(),
                    DefTInner::FunT(_, _) | DefTInner::ClassT(_) | DefTInner::PolyT(_)
                ) =>
            {
                match type_util::statics(&t) {
                    Some(statics) => on_type(cx, concretize, reason, local_module, statics.dupe()),
                    None => Ok(local_module),
                }
            }
            // ObjT CommonJS export values have their properties turned into named exports.
            TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::ObjT(_)) => {
                if let DefTInner::ObjT(o) = def_t.deref() {
                    let props_tmap = o.props_tmap.dupe();
                    let proto_t = &o.proto_t;
                    // Copy props from the prototype
                    let module_type =
                        on_type(cx, concretize, reason.dupe(), local_module, proto_t.dupe())?;
                    // Copy own props
                    let own_props = cx.find_props(props_tmap);
                    let own_exports: exports::T =
                        own_props.extract_named_exports().into_iter().collect();
                    export_named_t_kit::mod_module_t(
                        cx,
                        own_exports,
                        exports::T::new(),
                        ExportKind::DirectExport,
                        &module_type,
                    );
                    Ok(module_type)
                } else {
                    unreachable!()
                }
            }
            // InstanceT CommonJS export values have their properties turned into named exports.
            TypeInner::DefT(_, def_t) if matches!(def_t.deref(), DefTInner::InstanceT(_)) => {
                if let DefTInner::InstanceT(inst) = def_t.deref() {
                    let own_props = inst.inst.own_props.dupe();
                    let proto_props = inst.inst.proto_props.dupe();

                    let extract_named_exports =
                        |cx: &mut Context<'_>, id: properties::Id| -> exports::T {
                            let props = cx.find_props(id);
                            let filtered: properties::PropertiesMap = props
                                .iter()
                                .filter(|(name, _)| !is_munged_prop_name(cx, name))
                                .map(|(name, prop)| (name.dupe(), prop.dupe()))
                                .collect();
                            filtered.extract_named_exports().into_iter().collect()
                        };

                    // Copy own props
                    let own_exports = extract_named_exports(cx, own_props);
                    export_named_t_kit::mod_module_t(
                        cx,
                        own_exports,
                        exports::T::new(),
                        ExportKind::DirectExport,
                        &local_module,
                    );

                    // Copy proto props
                    // TODO: own props should take precedence
                    let proto_exports = extract_named_exports(cx, proto_props);
                    export_named_t_kit::mod_module_t(
                        cx,
                        proto_exports,
                        exports::T::new(),
                        ExportKind::DirectExport,
                        &local_module,
                    );
                    Ok(local_module)
                } else {
                    unreachable!()
                }
            }
            // An intersection, such as an object type with several call signatures or an
            // overloaded function, has the properties of all its members. Members are visited
            // last to first so that the first member that has a property provides its export,
            // as in a property read on the intersection.
            TypeInner::IntersectionT(_, rep) => {
                let members: Vec<Type> = rep.members_iter().duped().collect();
                members
                    .into_iter()
                    .rev()
                    .try_fold(local_module, |module, member| {
                        on_type(cx, concretize, reason.dupe(), module, member)
                    })
            }
            // If the module is exporting any or Object, then we allow any named import.
            TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => {
                let mut module_export_types = local_module.module_export_types.clone();
                module_export_types.has_every_named_export = true;
                Ok(ModuleType::new(ModuleTypeInner {
                    module_reason: local_module.module_reason.dupe(),
                    module_export_types,
                    module_is_strict: local_module.module_is_strict,
                    module_available_platforms: local_module.module_available_platforms.clone(),
                }))
            }
            // All other CommonJS export value types do not get merged into the named
            // exports tmap in any special way.
            _ => Ok(local_module),
        }
    }
}

pub enum ExportClassification {
    FoundValue(NamedSymbol),
    FoundTypeOnly(NamedSymbol),
    /// A value re-exported for type-only use.
    FoundTypeOnlyValue(NamedSymbol),
    UnknownButAllowedByEveryNamedExport,
    ExportMissing,
}

pub mod import_export_utils {
    use std::collections::BTreeSet;
    use std::rc::Rc;

    use dupe::Dupe;
    use dupe::OptionDupedExt;
    use flow_aloc::ALoc;
    use flow_common::flow_import_specifier::FlowImportSpecifier;
    use flow_common::flow_import_specifier::Userland;
    use flow_common::flow_symbol::Symbol;
    use flow_common::platform_set::PlatformSet;
    use flow_common::reason::Name;
    use flow_common::reason::Reason;
    use flow_common::reason::VirtualReasonDesc;
    use flow_common::reason::mk_reason;
    use flow_data_structure_wrapper::smol_str::FlowSmolStr;
    use flow_parser::ast::statement::ImportKind as AstImportKind;
    use flow_typing_context::Context;
    use flow_typing_context::ResolvedRequire;
    use flow_typing_errors::error_message::EExpectedModuleLookupFailedData;
    use flow_typing_errors::error_message::EMissingPlatformSupportWithAvailablePlatformsData;
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_errors::intermediate_error_types::ExpectedModulePurpose;
    use flow_typing_flow_js_env::FlowJsEnv;
    use flow_typing_type::type_::AnySource;
    use flow_typing_type::type_::ImportKind;
    use flow_typing_type::type_::ModuleType;
    use flow_typing_type::type_::NamedSymbol;
    use flow_typing_type::type_::NamespaceType;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::any_t;
    use flow_typing_type::type_::exports;
    use flow_typing_type::type_util::loc_of_t;
    use flow_utils_concurrency::job_error::JobError;

    use super::ConcretizeForImportsExportsFn;
    use super::ExportClassification;
    use super::FlowJsException;
    use super::add_output_with_env;
    use super::cannot_import_global_libdef_error;
    use super::import_default_t_kit;
    use super::import_module_ns_t_kit;
    use super::import_named_t_kit;
    use super::import_typeof_t_kit;
    use super::lookup_builtin_module_error;

    fn check_platform_availability<'cx>(
        cx: &mut Context<'cx>,
        error_loc: ALoc,
        imported_module_available_platforms: Option<&PlatformSet>,
    ) -> Result<(), FlowJsException> {
        let current_module_available_platforms = cx.available_platforms();
        match (
            current_module_available_platforms,
            imported_module_available_platforms,
        ) {
            (None, None) | (None, Some(_)) | (Some(_), None) => Ok(()),
            (Some(required_platforms), Some(available_platforms)) => {
                let file_options = cx.file_options();
                let required_platforms = required_platforms.to_platform_string_set(&file_options);
                let available_platforms = available_platforms.to_platform_string_set(&file_options);
                let missing_platforms: BTreeSet<_> = required_platforms
                    .difference(&available_platforms)
                    .cloned()
                    .collect();
                if !missing_platforms.is_empty() {
                    let message = ErrorMessage::EMissingPlatformSupportWithAvailablePlatforms(
                        Box::new(EMissingPlatformSupportWithAvailablePlatformsData {
                            loc: error_loc,
                            available_platforms,
                            required_platforms,
                        }),
                    );
                    add_output_with_env(cx, &FlowJsEnv::entry(), message)?;
                }
                Ok(())
            }
        }
    }

    pub fn get_module_type_or_any<'cx>(
        cx: &mut Context<'cx>,
        perform_platform_validation: bool,
        import_kind_for_untyped_import_validation: Option<ImportKind>,
        loc: ALoc,
        mref: Userland,
    ) -> Result<Result<ModuleType, Type>, FlowJsException> {
        let env = &FlowJsEnv::entry();
        if cx.in_declare_module() || cx.file().is_lib_file() || cx.is_builtin_ts_module(cx.file()) {
            match cx.builtin_module_opt(&mref) {
                Some((_reason, m)) => Ok(m),
                None => {
                    let err_t =
                        lookup_builtin_module_error(cx, &FlowSmolStr::new(mref.as_str()), loc)?;
                    Ok(Err(err_t))
                }
            }
        } else {
            let module_type_or_any =
                match cx.find_require(&FlowImportSpecifier::Userland(mref.dupe())) {
                    ResolvedRequire::TypedModule(f, _) => f(cx)?,
                    ResolvedRequire::UncheckedModule(module_def_loc) => {
                        if let Some(import_kind) = &import_kind_for_untyped_import_validation {
                            match import_kind {
                                ImportKind::ImportType | ImportKind::ImportTypeof => {
                                    let message = ErrorMessage::EUntypedTypeImport(Box::new((
                                        loc.dupe(),
                                        mref.dupe(),
                                    )));
                                    add_output_with_env(cx, env, message)?;
                                }
                                ImportKind::ImportValue => {
                                    let message = ErrorMessage::EUntypedImport(Box::new((
                                        loc.dupe(),
                                        mref.dupe(),
                                    )));
                                    add_output_with_env(cx, env, message)?;
                                }
                            }
                        }
                        Err(any_t::why(
                            AnySource::Untyped,
                            mk_reason(None, module_def_loc),
                        ))
                    }
                    ResolvedRequire::MissingModule => Err(lookup_builtin_module_error(
                        cx,
                        &FlowSmolStr::new(mref.as_str()),
                        loc.dupe(),
                    )?),
                    ResolvedRequire::GlobalLibdefModule(libdef) => {
                        Err(cannot_import_global_libdef_error(
                            cx,
                            &FlowSmolStr::new(mref.as_str()),
                            &FlowSmolStr::new(libdef.as_str()),
                            loc.dupe(),
                        )?)
                    }
                };
            let need_platform_validation =
                perform_platform_validation && cx.file_options().multi_platform;
            if need_platform_validation {
                match &module_type_or_any {
                    Ok(m) => {
                        if need_platform_validation {
                            check_platform_availability(
                                cx,
                                loc.dupe(),
                                m.module_available_platforms.as_ref(),
                            )?;
                        }
                    }
                    Err(_) => {}
                }
            }
            Ok(module_type_or_any)
        }
    }

    pub fn get_imported_type<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        singleton_concretize_type_for_imports_exports: &dyn Fn(
            &mut Context<'cx>,
            Reason,
            Type,
        )
            -> Result<Type, FlowJsException>,
        import_reason: Reason,
        module_name: Userland,
        source_module: &Result<ModuleType, Type>,
        import_kind: ImportKind,
        remote_name: &FlowSmolStr,
        local_name: &FlowSmolStr,
    ) -> Result<(Option<ALoc>, Type), FlowJsException> {
        let is_strict = cx.is_strict();
        let strictness_kind = cx.type_strictness_kind();
        let mut name_def_loc_ref: Option<ALoc> = None;
        let with_concretized_type =
            |cx: &mut Context<'cx>, r: Reason, f: ConcretizeForImportsExportsFn, t: Type| -> Type {
                match singleton_concretize_type_for_imports_exports(cx, r.dupe(), t) {
                    Ok(t) => f(cx, t),
                    Err(_) => Type::new(TypeInner::AnyT(r, AnySource::AnyError(None))),
                }
            };
        let t = match source_module {
            Ok(m) => {
                if remote_name == "default" {
                    let (name_loc_opt, t) = import_default_t_kit::on_module_t_with_env(
                        cx,
                        env,
                        &with_concretized_type,
                        import_reason.dupe(),
                        import_kind,
                        local_name,
                        module_name,
                        is_strict,
                        m,
                    )?;
                    name_def_loc_ref = name_loc_opt;
                    t
                } else {
                    let (name_loc_opt, t) = import_named_t_kit::on_module_t_with_env(
                        cx,
                        env,
                        &with_concretized_type,
                        import_reason.dupe(),
                        import_kind.clone(),
                        remote_name,
                        module_name,
                        is_strict,
                        strictness_kind,
                        m,
                    )?;
                    name_def_loc_ref = name_loc_opt;
                    t
                }
            }
            Err(t) => t.dupe(),
        };
        let name_def_loc = name_def_loc_ref;
        Ok((name_def_loc, t))
    }

    pub fn get_module_namespace_type<'cx>(
        cx: &mut Context<'cx>,
        reason: Reason,
        namespace_symbol: Symbol,
        source_module: &Result<ModuleType, Type>,
    ) -> Result<Type, FlowJsException> {
        let is_strict = cx.is_strict();
        Ok(match source_module {
            Ok(m) => {
                let strictness_kind = cx.type_strictness_kind();
                let import_module_ns_t_kit::ModuleNamespaceParts {
                    values_type,
                    types_tmap,
                    type_only_values_tmap,
                } = import_module_ns_t_kit::on_module_t(
                    cx,
                    false,
                    reason,
                    is_strict,
                    strictness_kind,
                    m,
                )?;
                Type::new(TypeInner::NamespaceT(Rc::new(NamespaceType {
                    namespace_symbol,
                    values_type,
                    types_tmap,
                    type_only_values_tmap,
                })))
            }
            Err(t) => t.dupe(),
        })
    }

    pub fn import_namespace_specifier_type<'cx>(
        cx: &mut Context<'cx>,
        import_reason: Reason,
        import_kind: &AstImportKind,
        module_name: Userland,
        namespace_symbol: Symbol,
        source_module: &Result<ModuleType, Type>,
        local_loc: ALoc,
    ) -> Result<Type, FlowJsException> {
        match import_kind {
            AstImportKind::ImportType => {
                get_module_namespace_type(cx, import_reason, namespace_symbol, source_module)
            }
            AstImportKind::ImportTypeof => {
                let module_ns_t = get_module_namespace_type(
                    cx,
                    import_reason.dupe(),
                    namespace_symbol,
                    source_module,
                )?;
                Ok(import_typeof_t_kit::on_concrete_type(
                    cx,
                    import_reason,
                    "*",
                    &module_ns_t,
                ))
            }
            AstImportKind::ImportValue => {
                let reason = mk_reason(None, local_loc.dupe());
                let namespace_symbol =
                    Symbol::mk_module_symbol(FlowSmolStr::new(module_name.as_str()), local_loc);
                get_module_namespace_type(cx, reason, namespace_symbol, source_module)
            }
        }
    }

    pub fn type_kind_of_kind(kind: &AstImportKind) -> ImportKind {
        match kind {
            AstImportKind::ImportType => ImportKind::ImportType,
            AstImportKind::ImportTypeof => ImportKind::ImportTypeof,
            AstImportKind::ImportValue => ImportKind::ImportValue,
        }
    }

    pub fn import_named_specifier_type<'cx>(
        cx: &mut Context<'cx>,
        import_reason: Reason,
        singleton_concretize_type_for_imports_exports: &dyn Fn(
            &mut Context<'cx>,
            Reason,
            Type,
        )
            -> Result<Type, FlowJsException>,
        import_kind: &AstImportKind,
        module_name: Userland,
        source_module: &Result<ModuleType, Type>,
        remote_name: &FlowSmolStr,
        local_name: &FlowSmolStr,
    ) -> Result<(Option<ALoc>, Type), FlowJsException> {
        let env = &FlowJsEnv::entry();
        let import_kind = type_kind_of_kind(import_kind);
        get_imported_type(
            cx,
            env,
            singleton_concretize_type_for_imports_exports,
            import_reason,
            module_name,
            source_module,
            import_kind,
            remote_name,
            local_name,
        )
    }

    pub fn import_default_specifier_type<'cx>(
        cx: &mut Context<'cx>,
        import_reason: Reason,
        singleton_concretize_type_for_imports_exports: &dyn Fn(
            &mut Context<'cx>,
            Reason,
            Type,
        )
            -> Result<Type, FlowJsException>,
        import_kind: &AstImportKind,
        module_name: Userland,
        source_module: &Result<ModuleType, Type>,
        local_name: &FlowSmolStr,
    ) -> Result<(Option<ALoc>, Type), FlowJsException> {
        let env = &FlowJsEnv::entry();
        let import_kind = type_kind_of_kind(import_kind);
        get_imported_type(
            cx,
            env,
            singleton_concretize_type_for_imports_exports,
            import_reason,
            module_name,
            source_module,
            import_kind,
            &FlowSmolStr::new_inline("default"),
            local_name,
        )
    }

    pub fn import_named_specifier_type_for_extends<'cx>(
        cx: &mut Context<'cx>,
        import_reason: Reason,
        import_kind: &AstImportKind,
        module_name: Userland,
        source_module: &Result<ModuleType, Type>,
        remote_name: &FlowSmolStr,
    ) -> Result<Type, FlowJsException> {
        let import_kind = type_kind_of_kind(import_kind);
        let is_strict = cx.is_strict();
        match source_module {
            Ok(m) => {
                let strictness_kind = cx.type_strictness_kind();
                let (_name_loc_opt, t) = import_named_t_kit::on_module_t_for_extends(
                    cx,
                    import_reason,
                    import_kind,
                    remote_name,
                    module_name,
                    is_strict,
                    strictness_kind,
                    m,
                )?;
                Ok(t)
            }
            Err(t) => Ok(t.dupe()),
        }
    }

    pub fn import_default_specifier_type_for_extends<'cx>(
        cx: &mut Context<'cx>,
        import_reason: Reason,
        import_kind: &AstImportKind,
        module_name: Userland,
        source_module: &Result<ModuleType, Type>,
        local_name: &FlowSmolStr,
    ) -> Result<Type, FlowJsException> {
        let import_kind = type_kind_of_kind(import_kind);
        let is_strict = cx.is_strict();
        match source_module {
            Ok(m) => {
                let (_name_loc_opt, t) = import_default_t_kit::on_module_t_for_extends(
                    cx,
                    import_reason,
                    import_kind,
                    local_name.as_str(),
                    module_name,
                    is_strict,
                    m,
                )?;
                Ok(t)
            }
            Err(t) => Ok(t.dupe()),
        }
    }

    pub fn cjs_require_type<'cx>(
        cx: &mut Context<'cx>,
        reason: Reason,
        namespace_symbol: Symbol,
        standard_cjs_esm_interop: bool,
        source_module: &Result<ModuleType, Type>,
    ) -> Result<(Option<ALoc>, Type), FlowJsException> {
        let is_strict = cx.is_strict();
        Ok(match source_module {
            Ok(m) => {
                let strictness_kind = cx.type_strictness_kind();
                let (t, def_loc) = super::cjs_require_t_kit::on_module_t(
                    cx,
                    reason,
                    namespace_symbol,
                    is_strict,
                    strictness_kind,
                    standard_cjs_esm_interop,
                    m,
                )?;
                (Some(def_loc), t)
            }
            Err(t) => (None, t.dupe()),
        })
    }

    pub fn get_implicitly_imported_react_type<'cx>(
        cx: &mut Context<'cx>,
        loc: ALoc,
        singleton_concretize_type_for_imports_exports: &dyn Fn(
            &mut Context<'cx>,
            Reason,
            Type,
        )
            -> Result<Type, FlowJsException>,
        purpose: ExpectedModulePurpose,
    ) -> Result<Type, FlowJsException> {
        get_implicitly_imported_react_type_with_env(
            cx,
            &FlowJsEnv::entry(),
            loc,
            singleton_concretize_type_for_imports_exports,
            purpose,
        )
    }

    pub fn get_implicitly_imported_react_type_with_env<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        loc: ALoc,
        singleton_concretize_type_for_imports_exports: &dyn Fn(
            &mut Context<'cx>,
            Reason,
            Type,
        )
            -> Result<Type, FlowJsException>,
        purpose: ExpectedModulePurpose,
    ) -> Result<Type, FlowJsException> {
        let react_userland = Userland::from_smol_str(FlowSmolStr::new("react"));
        let source_module = match cx.exact_builtin_module_opt("react") {
            Some((_reason, module)) => module,
            None => {
                let reason = mk_reason(None, loc.dupe());
                add_output_with_env(
                    cx,
                    env,
                    ErrorMessage::EExpectedModuleLookupFailed(Box::new(
                        EExpectedModuleLookupFailedData {
                            loc: loc.dupe(),
                            name: FlowSmolStr::new("react"),
                            expected_module_purpose: purpose.clone(),
                        },
                    )),
                )?;
                Err(any_t::error(reason))
            }
        };
        let (name, reason, import_kind) = match &purpose {
            ExpectedModulePurpose::ReactModuleForJSXFragment => (
                "Fragment",
                mk_reason(
                    VirtualReasonDesc::RIdentifier("Fragment".into()),
                    loc.dupe(),
                ),
                ImportKind::ImportValue,
            ),
            ExpectedModulePurpose::ReactModuleForReactClassComponent => (
                "Component",
                mk_reason(
                    VirtualReasonDesc::RIdentifier("Component".into()),
                    loc.dupe(),
                ),
                ImportKind::ImportValue,
            ),
            ExpectedModulePurpose::ReactModuleForReactMixedElementType => (
                "MixedElement",
                mk_reason(
                    VirtualReasonDesc::RType("React.MixedElement".into()),
                    loc.dupe(),
                ),
                ImportKind::ImportType,
            ),
            ExpectedModulePurpose::ReactModuleForReactNodeType => (
                "Node",
                mk_reason(VirtualReasonDesc::RType("React.Node".into()), loc.dupe()),
                ImportKind::ImportType,
            ),
            ExpectedModulePurpose::ReactModuleForReactRefSetterType => (
                "RefSetter",
                mk_reason(
                    VirtualReasonDesc::RType("React.RefSetter".into()),
                    loc.dupe(),
                ),
                ImportKind::ImportType,
            ),
            ExpectedModulePurpose::ReactModuleForReactElementRefType => (
                "ElementRef",
                mk_reason(
                    VirtualReasonDesc::RType("React.ElementRef".into()),
                    loc.dupe(),
                ),
                ImportKind::ImportType,
            ),
            ExpectedModulePurpose::ReactModuleForReactManagedAttributesType => (
                "ReactManagedAttributes",
                mk_reason(
                    VirtualReasonDesc::RType("React.ReactManagedAttributes".into()),
                    loc.dupe(),
                ),
                ImportKind::ImportType,
            ),
        };
        let name = FlowSmolStr::new(name);
        let (_name_def_loc, t) = get_imported_type(
            cx,
            env,
            singleton_concretize_type_for_imports_exports,
            reason,
            react_userland,
            &source_module,
            import_kind,
            &name,
            &name,
        )?;
        Ok(t)
    }

    /// The value exports of `module_`, with the `module.exports` of a CommonJS module as its
    /// `default`.
    fn value_exports_with_cjs_default<'cx>(
        cx: &mut Context<'cx>,
        module_: &ModuleType,
    ) -> exports::T {
        let exports = &module_.module_export_types;
        let mut value_exports_tmap = cx.find_exports(exports.value_exports_tmap);
        match &exports.cjs_export {
            Some(cjs) => {
                let name_loc = Some(match &cjs.def_loc {
                    None => loc_of_t(&cjs.type_).dupe(),
                    Some(l) => l.dupe(),
                });
                value_exports_tmap.insert(
                    Name::new(FlowSmolStr::new("default")),
                    NamedSymbol::new(name_loc, None, cjs.type_.dupe(), None),
                );
            }
            None => {}
        }
        value_exports_tmap
    }

    pub fn classify_named_export<'cx>(
        cx: &mut Context<'cx>,
        module_: &ModuleType,
        export_name: &FlowSmolStr,
    ) -> ExportClassification {
        let exports = &module_.module_export_types;
        let value_exports_tmap = value_exports_with_cjs_default(cx, module_);
        let type_exports_tmap = cx.find_exports(exports.type_exports_tmap);
        let type_only_value_exports_tmap = cx.find_exports(exports.type_only_value_exports_tmap);
        let key = Name::new(export_name.dupe());
        if let Some(sym) = value_exports_tmap.get(&key) {
            ExportClassification::FoundValue(sym.dupe())
        } else if let Some(sym) = type_exports_tmap.get(&key) {
            ExportClassification::FoundTypeOnly(sym.dupe())
        } else if let Some(sym) = type_only_value_exports_tmap.get(&key) {
            ExportClassification::FoundTypeOnlyValue(sym.dupe())
        } else if exports.has_every_named_export {
            ExportClassification::UnknownButAllowedByEveryNamedExport
        } else {
            ExportClassification::ExportMissing
        }
    }

    /// The value of the named export `export_name` of `module_`, which `typeof` reads: its value
    /// export, else a value it re-exports for type-only use.
    pub fn named_export_value<'cx>(
        cx: &mut Context<'cx>,
        module_: &ModuleType,
        export_name: &FlowSmolStr,
    ) -> Option<NamedSymbol> {
        let value_exports_tmap = value_exports_with_cjs_default(cx, module_);
        let type_only_value_exports_tmap =
            cx.find_exports(module_.module_export_types.type_only_value_exports_tmap);
        import_named_t_kit::find_value_export(
            &value_exports_tmap,
            &type_only_value_exports_tmap,
            &Name::new(export_name.dupe()),
        )
        .duped()
    }

    /// The typed module `source` names, looked up without reporting errors. `in_declare_module`
    /// says whether the import is in a `declare module`, which reads library modules.
    pub fn imported_module_opt<'cx>(
        cx: &mut Context<'cx>,
        in_declare_module: bool,
        source: &FlowImportSpecifier,
    ) -> Result<Option<ModuleType>, JobError> {
        if in_declare_module {
            Ok(match source {
                FlowImportSpecifier::Userland(mref) => {
                    cx.builtin_module_opt(mref).and_then(|(_reason, m)| m.ok())
                }
            })
        } else {
            match cx.find_require(source) {
                ResolvedRequire::TypedModule(f, _) => Ok(f(cx)?.ok()),
                _ => Ok(None),
            }
        }
    }

    /// How the module of the TypeScript import at `def_loc` exports the imported name, if the
    /// module and the import are known.
    pub fn classify_ts_import<'cx>(
        cx: &mut Context<'cx>,
        def_loc: &ALoc,
    ) -> Result<Option<ExportClassification>, JobError> {
        let Some((source, remote_name)) = cx.find_ts_import_provenance(def_loc) else {
            return Ok(None);
        };
        let in_declare_module = cx.in_declare_module();
        let Some(m) = imported_module_opt(cx, in_declare_module, &source)? else {
            return Ok(None);
        };
        Ok(Some(classify_named_export(cx, &m, &remote_name)))
    }
}

// *******************
// * GetPropT helper *
// *******************

pub fn method_property_for_read(
    method_accessible: bool,
    p: flow_typing_type::type_::Property,
) -> flow_typing_type::type_::Property {
    use std::ops::Deref;

    use flow_typing_type::type_::PropertyInner;
    use flow_typing_type::type_::properties;

    match p.deref() {
        PropertyInner::Method {
            key_loc,
            type_: t,
            optional,
            writable,
        } => flow_typing_type::type_::Property::new(PropertyInner::Method {
            key_loc: key_loc.dupe(),
            type_: properties::method_to_function(t, method_accessible),
            optional: *optional,
            writable: *writable,
        }),
        _ => p,
    }
}

static INT_REGEX: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^-?(0|[1-9][0-9]*)$").unwrap());

pub fn is_str_intlike(s: &str) -> bool {
    INT_REGEX.is_match(s)
}

/// Returns the value of an int-like string key (for example `"0"` or `"42"`)
/// when it is a JavaScript safe integer, or `None` otherwise. Pairs the
/// `is_str_intlike` shape check with the safe-integer bound the numeric-key call
/// sites need before treating the string as a number.
fn intlike_str_safe_int(s: &str) -> Option<f64> {
    if !is_str_intlike(s) {
        return None;
    }
    match s.parse::<f64>() {
        Ok(value) if flow_common::js_number::is_float_safe_integer(value) => Some(value),
        Ok(_) | Err(_) => None,
    }
}

/// Whether an element-access key is an array index: a number, or an int-like
/// string whose value is a safe integer, since `arr['0']` indexes the array just
/// like `arr[0]`. An int-like string outside the safe-integer range is not an
/// index, so it is left to named member access, the same as `arr['map']`.
pub fn is_array_index_key(def_t: &DefTInner) -> bool {
    match def_t {
        DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. } => true,
        DefTInner::SingletonStrT { value, .. } => intlike_str_safe_int(value).is_some(),
        _ => false,
    }
}

/// If `l` is an int-like string singleton whose value is a safe integer (for
/// example the `'0'` in `arr['0']`), returns the equivalent numeric singleton so
/// the array-index path resolves it as an index. Returns `None` for any other
/// key.
pub fn intlike_str_key_as_num(l: &Type) -> Option<Type> {
    use std::ops::Deref;

    use dupe::Dupe;
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::NumberLiteral;
    use flow_typing_type::type_util::reason_of_t;

    let TypeInner::DefT(_, def_t) = l.deref() else {
        return None;
    };
    let DefTInner::SingletonStrT { value, from_annot } = def_t.deref() else {
        return None;
    };
    let float = intlike_str_safe_int(value)?;
    Some(Type::new(TypeInner::DefT(
        reason_of_t(l).dupe(),
        DefT::new(DefTInner::SingletonNumT {
            from_annot: *from_annot,
            value: NumberLiteral(float, value.dupe()),
        }),
    )))
}

pub fn type_of_key_name(name: Name, reason: &Reason) -> Type {
    type_of_key_name_with_env(&FlowJsEnv::entry(), name, reason)
}

pub fn type_of_key_name_with_env(env: &FlowJsEnv, name: Name, reason: &Reason) -> Type {
    use flow_typing_type::type_::DefT;

    let str = match &name {
        Name::Symbol(sym) => {
            let key_reason = reason.dupe().replace_desc(None);
            return Type::new(TypeInner::DefT(
                key_reason,
                DefT::new(DefTInner::UniqueSymbolT(UniqueSymbolTData {
                    symbol: sym.dupe(),
                    from_annot: true,
                })),
            ));
        }
        Name::Str(s) => s,
    };

    let str_key = || {
        let key_reason = reason.dupe().replace_desc(None);
        Type::new(TypeInner::DefT(
            key_reason,
            DefT::new(DefTInner::SingletonStrT {
                value: str.dupe(),
                from_annot: true,
            }),
        ))
    };

    // We don't want the `NumericStrKeyT` type to leak out of the obj-to-obj
    // subtyping check context. Other than `Object.key` and `$Keys`, which
    // already we ensure always return a string, another way this type could
    // leak out is during implicit instantiation, e.g. for a function like
    // ```
    // // declare function f<K>({+[K]: mixed}): K;
    // f({1: true});
    // ```
    // So, if we are in implicit instantiation, we always treat this as a string.
    if !env.in_implicit_instantiation()
        && let Some(value) = flow_common::js_number::canonical_numeric_property_value(str)
    {
        let key_reason = reason.dupe().update_desc(|_| None);
        Type::new(TypeInner::DefT(
            key_reason,
            DefT::new(DefTInner::NumericStrKeyT(
                flow_typing_type::type_::NumberLiteral(
                    value,
                    flow_data_structure_wrapper::smol_str::FlowSmolStr::new(str),
                ),
            )),
        ))
    } else {
        str_key()
    }
}

/// Everything needed to continue a property lookup along the prototype chain, handed to
/// [`GetPropHelper::cg_lookup`].
pub struct CgLookupArgs {
    pub reason_op: Reason,
    pub lookup_kind: flow_typing_type::type_::LookupKind,
    pub indexer_fallback: Option<Box<flow_typing_type::type_::IndexerFallbackData>>,
    pub propref: flow_typing_type::type_::PropRef,
    pub use_op: UseOp,
    pub ids: flow_typing_type::type_::properties::Set,
    /// The prototype chain followed so far; see [flow_typing_type::type_::ChainAlternative].
    pub chain: Chain,
    /// Whether indexed-access lookups skip non-matching indexers on intermediate ancestors so
    /// supertype properties and indexers are checked before failing.
    pub ignore_dicts: bool,
    /// The language of the file the access is written in.
    pub access_strictness_kind: TypeStrictnessKind,
}

pub trait GetPropHelper {
    type R;

    fn dict_read_check<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        use_op: &UseOp,
        pair: (&Type, &Type),
    ) -> Result<(), FlowJsException>;

    fn cg_lookup<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        obj_t: Type,
        method_accessible: bool,
        super_t: Type,
        args: CgLookupArgs,
    ) -> Result<Self::R, FlowJsException>;

    fn mk_react_dro<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        dro: &flow_typing_type::type_::ReactDro,
        t: Type,
    ) -> Type;

    fn return_<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        use_op: UseOp,
        trace: DepthTrace,
        t: Type,
    ) -> Result<Self::R, FlowJsException>;

    fn error_type<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        reason: Reason,
    ) -> Result<Self::R, FlowJsException>;

    fn cg_get_prop<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: DepthTrace,
        t: Type,
        args: (
            UseOp,
            Reason,
            Option<i32>,
            (Reason, flow_common::reason::Name),
        ),
        access_strictness_kind: TypeStrictnessKind,
    ) -> Result<Self::R, FlowJsException>;

    // When looking up a prop on an object with an indexer we can do a subtyping check to see if
    // the prop exists instead of assuming the indexer catches all non-enumerated props. This
    // allows us to check if e.g. the indexer on a props object may contain the key/ref props.
    // It's not possible to do this in all contexts that GetPropTKit is used, like annotation
    // inference, so we allow this behavior to be disabled by passing None. Note that this will
    // likely introduce inconsistent semantics and is undesirable, but at the time of writing this
    // comment we had no alternative for annotation inference.
    fn key_overlaps_with_indexer()
    -> Option<for<'b> fn(&mut Context<'b>, &FlowJsEnv, &Type, &Type) -> Result<bool, JobError>>;
}

/// Convert a numeric indexer key (`number` or a numeric literal from generic instantiation)
/// to its string-coerced form as an object property key, since JS coerces numeric
/// property keys to strings.
pub fn numeric_indexer_key_as_string(key: &Type) -> Option<Type> {
    use std::ops::Deref;

    use dupe::Dupe;
    use flow_data_structure_wrapper::smol_str::FlowSmolStr;
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_util;

    let reason = type_util::reason_of_t(key);
    match key.deref() {
        TypeInner::DefT(_, def_t) => match def_t.deref() {
            DefTInner::NumGeneralT(_) => Some(Type::new(TypeInner::TemplateLiteralT {
                reason: reason.dupe(),
                from_annot: false,
                quasis: vec![FlowSmolStr::new_inline(""), FlowSmolStr::new_inline("")],
                types: vec![key.dupe()],
            })),
            DefTInner::SingletonNumT { value, from_annot } => {
                let s = flow_common::js_number::numeric_property_name(value.0)?;
                Some(Type::new(TypeInner::DefT(
                    reason.dupe(),
                    DefT::new(DefTInner::SingletonStrT {
                        from_annot: *from_annot,
                        value: s,
                    }),
                )))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Whether `key` behaves as `any` under `is_sub` (both a supertype of `boolean`
/// and a subtype of `empty`), without calling `cx.find_resolved`.
pub fn is_any_indexer_key<E>(
    key: &Type,
    mut is_sub: impl FnMut(&Type, &Type) -> Result<bool, E>,
) -> Result<bool, E> {
    use dupe::Dupe;
    use flow_typing_type::type_::bool_module_t;
    use flow_typing_type::type_::empty_t;
    use flow_typing_type::type_util;

    let r = type_util::reason_of_t(key);
    let bool_t = bool_module_t::make(r.dupe());
    let empty_t = empty_t::why(r.dupe());
    Ok(is_sub(&bool_t, key)? && is_sub(key, &empty_t)?)
}

/// Pure structural subtyping check for indexer keys used where speculative
/// subtyping is unavailable (annotation inference, ObjectKit slice helpers).
/// Extends `type_util::quick_subtype` to distribute over `UnionT`, handle `AnyT`/
/// `EmptyT`, and match `NumericStrKeyT` against numeric/string/template keys.
pub fn annot_key_subtype(a: &Type, b: &Type) -> bool {
    use std::ops::Deref;

    use dupe::Dupe;
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::Literal;
    use flow_typing_type::type_::NumberLiteral;
    use flow_typing_type::type_util;

    // `quick_subtype` ignores `Literal` flavors on `StrGeneralT`/`NumGeneralT`/`BigIntGeneralT`,
    // so guard general (`AnyLiteral`) against truthy (`Truthy`) before falling through to `quick_subtype`.
    match (a.deref(), b.deref()) {
        (_, TypeInner::AnyT(_, _)) => return true,
        (TypeInner::AnyT(_, _), _) => return false,
        (TypeInner::DefT(_, d1), TypeInner::DefT(_, d2))
            if matches!(
                (d1.deref(), d2.deref()),
                (
                    DefTInner::StrGeneralT(Literal::AnyLiteral),
                    DefTInner::StrGeneralT(Literal::Truthy),
                ) | (
                    DefTInner::NumGeneralT(Literal::AnyLiteral),
                    DefTInner::NumGeneralT(Literal::Truthy),
                ) | (
                    DefTInner::BigIntGeneralT(Literal::AnyLiteral),
                    DefTInner::BigIntGeneralT(Literal::Truthy),
                )
            ) =>
        {
            return false;
        }
        _ => {}
    }
    if type_util::quick_subtype(None::<&mut fn(&Type)>, a, b) {
        return true;
    }
    match (a.deref(), b.deref()) {
        (TypeInner::DefT(_, d), _) if matches!(d.deref(), DefTInner::EmptyT) => true,
        (TypeInner::GenericT(g), _) => annot_key_subtype(&g.bound, b),
        (TypeInner::NominalT { nominal_type, .. }, _) => nominal_type
            .upper_t
            .as_ref()
            .is_some_and(|u| annot_key_subtype(u, b)),
        (TypeInner::StringMappingT { .. }, TypeInner::DefT(_, d))
            if matches!(d.deref(), DefTInner::StrGeneralT(Literal::AnyLiteral)) =>
        {
            true
        }
        (TypeInner::DefT(_, d), TypeInner::TemplateLiteralT { quasis, types, .. })
            if matches!(
                d.deref(),
                DefTInner::NumGeneralT(_) | DefTInner::SingletonNumT { .. }
            ) && quasis.len() == 2
                && quasis[0].is_empty()
                && quasis[1].is_empty()
                && types.len() == 1
                && matches!(types[0].deref(), TypeInner::DefT(_, td) if matches!(td.deref(), DefTInner::NumGeneralT(_))) =>
        {
            true
        }
        (TypeInner::UnionT(_, rep), _) => rep.members_iter().all(|m| annot_key_subtype(m, b)),
        (_, TypeInner::IntersectionT(_, rep)) => {
            rep.members_iter().all(|m| annot_key_subtype(a, m))
        }
        (TypeInner::IntersectionT(_, rep), TypeInner::UnionT(_, urep)) => {
            rep.members_iter().any(|m| annot_key_subtype(m, b))
                || urep.members_iter().any(|m| annot_key_subtype(a, m))
        }
        (TypeInner::IntersectionT(_, rep), _) => {
            rep.members_iter().any(|m| annot_key_subtype(m, b))
        }
        (_, TypeInner::UnionT(_, rep)) => rep.members_iter().any(|m| annot_key_subtype(a, m)),
        (TypeInner::DefT(r, d), _) if let DefTInner::NumericStrKeyT(num_lit) = d.deref() => {
            let as_num = Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::SingletonNumT {
                    from_annot: false,
                    value: NumberLiteral(num_lit.0, num_lit.1.dupe()),
                }),
            ));
            let as_str = Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::SingletonStrT {
                    from_annot: false,
                    value: num_lit.1.dupe(),
                }),
            ));
            annot_key_subtype(&as_num, b) || annot_key_subtype(&as_str, b)
        }
        _ => false,
    }
}

/// Whether indexer key `k1` is a sub-domain of indexer key `k2`.
/// Beyond ordinary subtyping, JS coerces numeric property keys to strings (`${number}`),
/// so a numeric key (that is neither `empty` nor `any`) is covered by any key type
/// accepting its string form (such as `string` or `${number}`).
/// Also distributes over `UnionT` on `k1` so mixed unions like ``number | `a${string}` `` are
/// recognized as sub-domains of `string`.
pub fn indexer_key_subtype<E>(
    k1: &Type,
    k2: &Type,
    mut is_sub: impl FnMut(&Type, &Type) -> Result<bool, E>,
) -> Result<bool, E> {
    fn inner<E>(
        k1: &Type,
        k2: &Type,
        is_sub: &mut dyn FnMut(&Type, &Type) -> Result<bool, E>,
    ) -> Result<bool, E> {
        use std::ops::Deref;

        use dupe::Dupe;
        use flow_data_structure_wrapper::smol_str::FlowSmolStr;
        use flow_typing_type::type_::bool_module_t;
        use flow_typing_type::type_::empty_t;
        use flow_typing_type::type_::num_module_t;
        use flow_typing_type::type_util;

        if is_sub(k1, k2)? {
            return Ok(true);
        }
        if let TypeInner::UnionT(_, rep) = k1.deref() {
            for m in rep.members_iter() {
                if !inner(m, k2, is_sub)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        }
        let r = type_util::reason_of_t(k1);
        let num_t = num_module_t::make(r.dupe());
        let empty_t = empty_t::why(r.dupe());
        let bool_t = bool_module_t::make(r.dupe());
        if is_sub(k1, &num_t)? && !is_sub(k1, &empty_t)? && !is_sub(&bool_t, k1)? {
            let num_str_t = numeric_indexer_key_as_string(k1).unwrap_or_else(|| {
                Type::new(TypeInner::TemplateLiteralT {
                    reason: r.dupe(),
                    from_annot: false,
                    quasis: vec![FlowSmolStr::new_inline(""), FlowSmolStr::new_inline("")],
                    types: vec![num_t],
                })
            });
            return is_sub(&num_str_t, k2);
        }
        Ok(false)
    }
    inner(k1, k2, &mut is_sub)
}

/// Whether two indexer key types may share at least one property key.
pub fn indexer_keys_overlap<E>(
    k1: &Type,
    k2: &Type,
    is_sub: impl FnMut(&Type, &Type) -> Result<bool, E>,
) -> Result<bool, E> {
    indexer_keys_overlap_impl(k1, k2, false, is_sub)
}

/// Sound over-approximation of [`indexer_keys_overlap`] for callers without speculative
/// subtyping (such as `ObjectKit` slice helpers): treats opaque/unresolved key wrappers
/// (`OpenT`, `AnnotT`, `EvalT`, etc.) as potentially overlapping.
pub fn indexer_keys_may_overlap<E>(
    k1: &Type,
    k2: &Type,
    is_sub: impl FnMut(&Type, &Type) -> Result<bool, E>,
) -> Result<bool, E> {
    indexer_keys_overlap_impl(k1, k2, true, is_sub)
}

fn indexer_keys_overlap_impl<E>(
    k1: &Type,
    k2: &Type,
    conservative_unknown: bool,
    mut is_sub: impl FnMut(&Type, &Type) -> Result<bool, E>,
) -> Result<bool, E> {
    fn inner<E>(
        k1: &Type,
        k2: &Type,
        conservative_unknown: bool,
        is_sub: &mut dyn FnMut(&Type, &Type) -> Result<bool, E>,
    ) -> Result<bool, E> {
        use std::ops::Deref;

        use dupe::Dupe;
        use flow_typing_type::type_::DefT;
        use flow_typing_type::type_::DefTInner;
        use flow_typing_type::type_::NumberLiteral;

        if matches!(k1.deref(), TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::EmptyT))
            || matches!(k2.deref(), TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::EmptyT))
        {
            return Ok(false);
        }
        if let TypeInner::UnionT(_, rep) = k1.deref() {
            for m in rep.members_iter() {
                if inner(m, k2, conservative_unknown, is_sub)? {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        if let TypeInner::UnionT(_, rep) = k2.deref() {
            for m in rep.members_iter() {
                if inner(k1, m, conservative_unknown, is_sub)? {
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        if indexer_key_subtype(k1, k2, |a, b| is_sub(a, b))?
            || indexer_key_subtype(k2, k1, |a, b| is_sub(a, b))?
        {
            return Ok(true);
        }
        match (k1.deref(), k2.deref()) {
            (TypeInner::GenericT(g), _) => {
                return inner(&g.bound, k2, conservative_unknown, is_sub);
            }
            (_, TypeInner::GenericT(g)) => {
                return inner(k1, &g.bound, conservative_unknown, is_sub);
            }
            (TypeInner::NominalT { nominal_type, .. }, _) => {
                return match &nominal_type.upper_t {
                    Some(u) => inner(u, k2, conservative_unknown, is_sub),
                    None => Ok(true),
                };
            }
            (_, TypeInner::NominalT { nominal_type, .. }) => {
                return match &nominal_type.upper_t {
                    Some(u) => inner(k1, u, conservative_unknown, is_sub),
                    None => Ok(true),
                };
            }
            (TypeInner::IntersectionT(_, rep), _) => {
                for m in rep.members_iter() {
                    if !inner(m, k2, conservative_unknown, is_sub)? {
                        return Ok(false);
                    }
                }
                return Ok(true);
            }
            (_, TypeInner::IntersectionT(_, rep)) => {
                for m in rep.members_iter() {
                    if !inner(k1, m, conservative_unknown, is_sub)? {
                        return Ok(false);
                    }
                }
                return Ok(true);
            }
            _ => {}
        }
        let is_disjoint_from_string = |t: &Type| {
            matches!(
                t.deref(),
                TypeInner::DefT(_, d)
                    if matches!(
                        d.deref(),
                        DefTInner::SymbolT
                            | DefTInner::UniqueSymbolT(_)
                            | DefTInner::BoolGeneralT
                            | DefTInner::SingletonBoolT { .. }
                            | DefTInner::BigIntGeneralT(_)
                            | DefTInner::SingletonBigIntT { .. }
                    )
            )
        };
        let is_brand_or_non_key = |t: &Type| {
            matches!(
                t.deref(),
                TypeInner::DefT(_, d)
                    if matches!(
                        d.deref(),
                        DefTInner::ObjT(_) | DefTInner::InstanceT(_) | DefTInner::MixedT(_, _)
                    )
            )
        };
        if is_brand_or_non_key(k1) || is_brand_or_non_key(k2) {
            return Ok(true);
        }
        let is_known_primitive_key = |t: &Type| {
            matches!(
                t.deref(),
                TypeInner::DefT(_, d)
                    if matches!(
                        d.deref(),
                        DefTInner::SymbolT
                            | DefTInner::UniqueSymbolT(_)
                            | DefTInner::BoolGeneralT
                            | DefTInner::SingletonBoolT { .. }
                            | DefTInner::BigIntGeneralT(_)
                            | DefTInner::SingletonBigIntT { .. }
                            | DefTInner::NumGeneralT(_)
                            | DefTInner::SingletonNumT { .. }
                            | DefTInner::NumericStrKeyT(_)
                            | DefTInner::StrGeneralT(_)
                            | DefTInner::SingletonStrT { .. }
                    )
            ) || matches!(
                t.deref(),
                TypeInner::TemplateLiteralT { .. } | TypeInner::StringMappingT { .. }
            )
        };
        if conservative_unknown && (!is_known_primitive_key(k1) || !is_known_primitive_key(k2)) {
            return Ok(true);
        }
        if matches!(
            k1.deref(),
            TypeInner::TemplateLiteralT { .. } | TypeInner::StringMappingT { .. }
        ) {
            return Ok(!is_disjoint_from_string(k2));
        }
        if matches!(
            k2.deref(),
            TypeInner::TemplateLiteralT { .. } | TypeInner::StringMappingT { .. }
        ) {
            return Ok(!is_disjoint_from_string(k1));
        }
        let numeric_str_as_num = |k: &Type| -> Option<Type> {
            let TypeInner::DefT(r, d) = k.deref() else {
                return None;
            };
            let DefTInner::SingletonStrT { value, .. } = d.deref() else {
                return None;
            };
            let n = match value.as_str() {
                "NaN" => f64::NAN,
                "Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                _ => flow_common::js_number::canonical_numeric_property_value(value)?,
            };
            Some(Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::SingletonNumT {
                    from_annot: false,
                    value: NumberLiteral(n, value.dupe()),
                }),
            )))
        };
        if let Some(as_num) = numeric_str_as_num(k1)
            && indexer_key_subtype(&as_num, k2, |a, b| is_sub(a, b))?
        {
            return Ok(true);
        }
        if let Some(as_num) = numeric_str_as_num(k2)
            && indexer_key_subtype(&as_num, k1, |a, b| is_sub(a, b))?
        {
            return Ok(true);
        }
        Ok(false)
    }
    inner(k1, k2, conservative_unknown, &mut is_sub)
}

/// Given a list of matching indexers, retain only the minimal (most specific) ones under
/// `indexer_key_subtype`. Preserves order among incomparable survivors.
pub fn most_specific_dicts<'a, E>(
    dicts: Vec<&'a flow_typing_type::type_::DictType>,
    mut is_sub: impl FnMut(&Type, &Type) -> Result<bool, E>,
) -> Result<Vec<&'a flow_typing_type::type_::DictType>, E> {
    if dicts.len() <= 1 {
        return Ok(dicts);
    }
    let mut result = Vec::with_capacity(dicts.len());
    for (i, &di) in dicts.iter().enumerate() {
        let mut dominated = false;
        for (j, &dj) in dicts.iter().enumerate() {
            if i == j {
                continue;
            }
            if indexer_key_subtype(&dj.key, &di.key, &mut is_sub)?
                && !indexer_key_subtype(&di.key, &dj.key, &mut is_sub)?
            {
                dominated = true;
                break;
            }
        }
        if !dominated {
            result.push(di);
        }
    }
    if result.is_empty() {
        Ok(dicts)
    } else {
        Ok(result)
    }
}

/// Union of the key types of a non-empty slice of indexers.
pub fn union_of_dict_keys(reason: Reason, dicts: &[flow_typing_type::type_::DictType]) -> Type {
    use dupe::Dupe;

    let keys: Vec<Type> = dicts.iter().map(|d| d.key.dupe()).collect();
    flow_typing_type::type_util::union_of_ts(reason, keys, None)
}

pub mod get_prop_t_kit {
    use std::ops::Deref;

    use dupe::Dupe;
    use dupe::IterDupedExt;
    use flow_common::polarity::Polarity;
    use flow_common::reason::Name;
    use flow_common::reason::Reason;
    use flow_common_utils::utils_js::typo_suggestion;
    use flow_data_structure_wrapper::ord_set::FlowOrdSet;
    use flow_data_structure_wrapper::smol_str::FlowSmolStr;
    use flow_typing_context::Context;
    use flow_typing_context::Cx;
    use flow_typing_errors::error_message::EObjectComputedPropertyAccessData;
    use flow_typing_errors::error_message::EPropNotReadableData;
    use flow_typing_errors::error_message::EnumInvalidMemberAccessData;
    use flow_typing_errors::error_message::EnumMemberAccess;
    use flow_typing_errors::error_message::EnumReferenceData;
    use flow_typing_errors::intermediate_error_types::InvalidObjKey;
    use flow_typing_flow_js_env::FlowJsEnv;
    use flow_typing_type::type_;
    use flow_typing_type::type_::ChainLink;
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::DepthTrace;
    use flow_typing_type::type_::DictType;
    use flow_typing_type::type_::FieldData;
    use flow_typing_type::type_::GenericTData;
    use flow_typing_type::type_::GetSetData;
    use flow_typing_type::type_::IndexerFallbackData;
    use flow_typing_type::type_::InstType;
    use flow_typing_type::type_::InstanceKind;
    use flow_typing_type::type_::LookupAction;
    use flow_typing_type::type_::LookupDefaultResult;
    use flow_typing_type::type_::LookupKind;
    use flow_typing_type::type_::NonstrictReturningData;
    use flow_typing_type::type_::ObjType;
    use flow_typing_type::type_::PropRef;
    use flow_typing_type::type_::Property;
    use flow_typing_type::type_::PropertyInner;
    use flow_typing_type::type_::PropertySource;
    use flow_typing_type::type_::PropertyType;
    use flow_typing_type::type_::ReactDro;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::TypeStrictnessKind;
    use flow_typing_type::type_::UseOp;
    use flow_typing_type::type_::any_t;
    use flow_typing_type::type_::inter_rep;
    use flow_typing_type::type_::name_of_propref;
    use flow_typing_type::type_::property;
    use flow_typing_type::type_::union_rep;
    use flow_typing_type::type_::unknown_use;
    use flow_typing_type::type_::void;
    use flow_typing_type::type_util;
    use flow_typing_type::type_util::reason_of_t;

    use super::CgLookupArgs;
    use super::FlowJsException;
    use super::GetPropHelper;
    use super::add_output_with_env;
    use super::any_result;
    use super::enum_proto;
    use super::is_dictionary_exempt;
    use super::is_exception_to_react_dro;
    use super::is_munged_prop_name;
    use super::method_property_for_read;
    use super::type_of_key_name_with_env;
    use crate::flow_js_utils::type_reference_with_reason_for_error;
    use crate::obj_type;

    pub fn perform_read_prop_action<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: &DepthTrace,
        use_op: UseOp,
        propref: &PropRef,
        p: PropertyType,
        ureason: &Reason,
        react_dro: &Option<ReactDro>,
    ) -> Result<F::R, FlowJsException> {
        match property::read_t_of_property_type(&p) {
            Some(t) => {
                let t = match react_dro {
                    Some(dro) if !is_exception_to_react_dro(propref) => {
                        F::mk_react_dro(cx, env, use_op.dupe(), dro, t)
                    }
                    _ => t,
                };
                F::return_(cx, env, unknown_use(), *trace, t)
            }
            None => {
                let (reason_prop, prop_name) = match propref {
                    PropRef::Named {
                        reason,
                        name,
                        from_indexed_access: false,
                    } => (reason.dupe(), Some(name.dupe())),
                    PropRef::Named {
                        reason,
                        name: _,
                        from_indexed_access: true,
                    } => (reason.dupe(), None),
                    PropRef::Computed { reason, .. } => (reason.dupe(), None),
                    PropRef::Constructor(reason) => (reason.dupe(), name_of_propref(propref)),
                };
                let msg = flow_typing_errors::error_message::ErrorMessage::EPropNotReadable(
                    Box::new(EPropNotReadableData {
                        prop_loc: reason_prop.loc().dupe(),
                        prop_name,
                        use_op,
                    }),
                );
                add_output_with_env(cx, env, msg)?;
                F::error_type(cx, env, *trace, ureason.dupe())
            }
        }
    }

    /// Whether a named property access can be served by an indexer whose key type is
    /// `key`. When the engine can run the subtyping test and the key is already resolved,
    /// ask it; otherwise fall back to flowing the key name into the indexer key, which
    /// accepts the match and reports any mismatch as an incompatibility instead.
    fn named_prop_matches_indexer<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: &DepthTrace,
        use_op: &UseOp,
        name: &Name,
        reason_op: &Reason,
        key: &Type,
    ) -> Result<bool, FlowJsException> {
        let name_t = type_of_key_name_with_env(env, name.dupe(), reason_op);
        match F::key_overlaps_with_indexer() {
            Some(key_overlaps_with_indexer) => {
                Ok(key_overlaps_with_indexer(cx, env, &name_t, key)?)
            }
            _ => {
                F::dict_read_check(cx, env, *trace, use_op, (&name_t, key))?;
                Ok(true)
            }
        }
    }

    fn computed_prop_matches_indexer<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: &DepthTrace,
        use_op: &UseOp,
        prop: &Type,
        key: &Type,
    ) -> Result<bool, FlowJsException> {
        match F::key_overlaps_with_indexer() {
            Some(key_overlaps_with_indexer) => Ok(key_overlaps_with_indexer(cx, env, prop, key)?),
            _ => {
                F::dict_read_check(cx, env, *trace, use_op, (prop, key))?;
                Ok(true)
            }
        }
    }

    /// Builtin array indexers describe positions, not named non-index properties.
    fn instance_dicts_for_prop<'a, 'cx>(
        cx: &mut Context<'cx>,
        inst: &'a InstType,
        propref: &PropRef,
    ) -> &'a [DictType] {
        if inst.inst_dicts.is_empty() {
            return &[];
        }
        if let PropRef::Named {
            name: Name::Str(name),
            ..
        } = propref
            && super::intlike_str_safe_int(name).is_none()
            && (super::is_builtin_class_id("Array", inst.class_id.dupe(), cx)
                || super::is_builtin_class_id("ReadonlyArray", inst.class_id.dupe(), cx))
        {
            &[]
        } else {
            &inst.inst_dicts
        }
    }

    enum MatchedDicts<'a> {
        /// No indexer matched `key_t`.
        NoMatch,
        /// `key_t` matched these minimal (most specific) resolved indexers.
        Specific(Vec<&'a DictType>),
        /// `key_t` is `any` — could hit any indexer, so values union rather than intersect.
        AnyKey,
        /// Either `key_t` or the candidate indexers contain unresolved tvars; caller must
        /// flow `key_t` into the union of these candidates' keys via `F::dict_read_check`
        /// and union their readable values (intersecting writable values).
        Unresolved(Vec<&'a DictType>),
        /// No single indexer covers `key_t`, but `key_t` is a subtype of the union of all
        /// indexer keys (e.g. a union or union-bounded opaque/generic key); caller combines
        /// the overlapping indexers' readable values by union and writable values by
        /// intersection instead of falling back to `error_indexer_property`.
        CoveredByUnion(Vec<&'a DictType>),
    }

    fn unwrap_key_bound<'b>(mut k: &'b Type) -> &'b Type {
        loop {
            match k.deref() {
                TypeInner::GenericT(g) => k = &g.bound,
                TypeInner::NominalT { nominal_type, .. } => match &nominal_type.upper_t {
                    Some(u) => k = u,
                    None => return k,
                },
                _ => return k,
            }
        }
    }

    /// Select the most specific indexers in `dicts` (when `dicts.len() > 1`) whose key
    /// covers `key_t`.
    fn match_dicts_for_key<'a, 'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        dicts: &'a [DictType],
        key_t: &Type,
    ) -> Result<MatchedDicts<'a>, FlowJsException> {
        match F::key_overlaps_with_indexer() {
            Some(key_is_subtype) => {
                // Note: despite the trait method's historical name, its FlowJs implementation
                // (`speculative_subtyping_succeeds_non_speculating`) checks full subtyping
                // `key_t <: d.key` (not partial overlap), so a union key that spans multiple
                // indexers is not added to `resolved_matches` and is handled via
                // `CoveredByUnion` below if the union of all indexer keys covers it.
                if super::is_any_indexer_key(key_t, |a, b| key_is_subtype(cx, env, a, b))? {
                    return Ok(MatchedDicts::AnyKey);
                }
                let mut resolved_matches = Vec::new();
                let mut abstract_may_match = Vec::new();
                for d in dicts {
                    if key_is_subtype(cx, env, key_t, &d.key)? {
                        resolved_matches.push(d);
                    } else if matches!(
                        d.key.deref(),
                        TypeInner::GenericT(_) | TypeInner::NominalT { .. }
                    ) {
                        let bound = unwrap_key_bound(&d.key);
                        let bound_may_overlap =
                            if matches!(bound.deref(), TypeInner::NominalT { .. }) {
                                // Unbounded opaque type: conservatively treat as potentially overlapping.
                                true
                            } else {
                                super::indexer_keys_overlap(
                                    unwrap_key_bound(key_t),
                                    bound,
                                    |a, b| key_is_subtype(cx, env, a, b),
                                )?
                            };
                        if bound_may_overlap {
                            abstract_may_match.push(d);
                        }
                    }
                }
                if !resolved_matches.is_empty() {
                    let mut specific = super::most_specific_dicts(resolved_matches, |a, b| {
                        key_is_subtype(cx, env, a, b)
                    })?;
                    if !abstract_may_match.is_empty() {
                        // A resolved indexer covers `key_t`, but an abstract (`GenericT`/opaque)
                        // indexer whose bound overlaps `key_t` could instantiate to a narrower key
                        // covering `key_t`, so union reads and intersect writes across both.
                        specific.extend(abstract_may_match);
                        Ok(MatchedDicts::Unresolved(specific))
                    } else {
                        Ok(MatchedDicts::Specific(specific))
                    }
                } else {
                    let all_keys = super::union_of_dict_keys(reason_of_t(key_t).dupe(), dicts);
                    if key_is_subtype(cx, env, key_t, &all_keys)? {
                        let bound_k = unwrap_key_bound(key_t);
                        let mut overlapping = Vec::new();
                        for d in dicts {
                            if super::indexer_keys_overlap(bound_k, &d.key, |a, b| {
                                key_is_subtype(cx, env, a, b)
                            })? {
                                overlapping.push(d);
                            }
                        }
                        if overlapping.is_empty() {
                            overlapping = dicts.iter().collect();
                        }
                        Ok(MatchedDicts::CoveredByUnion(overlapping))
                    } else {
                        Ok(MatchedDicts::NoMatch)
                    }
                }
            }
            None => {
                if matches!(key_t.deref(), TypeInner::AnyT(_, _)) {
                    return Ok(MatchedDicts::AnyKey);
                }
                // Annotation inference has no speculative subtyping; use `annot_key_subtype`
                // (which handles unions and numeric string keys) to pick matching indexers.
                let mut matches = Vec::new();
                let mut opaque = Vec::new();
                for d in dicts {
                    if super::annot_key_subtype(key_t, &d.key) {
                        matches.push(d);
                    } else if matches!(
                        d.key.deref(),
                        TypeInner::OpenT(_)
                            | TypeInner::AnnotT(_, _, _)
                            | TypeInner::GenericT(_)
                            | TypeInner::NominalT { .. }
                            | TypeInner::EvalT { .. }
                            | TypeInner::TypeAppT(_)
                    ) {
                        opaque.push(d);
                    }
                }
                let Ok(specific) =
                    super::most_specific_dicts::<std::convert::Infallible>(matches, |a, b| {
                        Ok(super::annot_key_subtype(a, b))
                    });
                if !opaque.is_empty() {
                    let mut candidates = specific;
                    candidates.extend(opaque);
                    Ok(MatchedDicts::Unresolved(candidates))
                } else if !specific.is_empty() {
                    Ok(MatchedDicts::Specific(specific))
                } else {
                    let all_keys = super::union_of_dict_keys(reason_of_t(key_t).dupe(), dicts);
                    if super::annot_key_subtype(key_t, &all_keys) {
                        let bound_k = unwrap_key_bound(key_t);
                        let mut overlapping = Vec::new();
                        for d in dicts {
                            let Ok(overlaps) =
                                super::indexer_keys_overlap::<std::convert::Infallible>(
                                    bound_k,
                                    &d.key,
                                    |a, b| Ok(super::annot_key_subtype(a, b)),
                                );
                            if overlaps {
                                overlapping.push(d);
                            }
                        }
                        if overlapping.is_empty() {
                            overlapping = dicts.iter().collect();
                        }
                        Ok(MatchedDicts::CoveredByUnion(overlapping))
                    } else {
                        Ok(MatchedDicts::NoMatch)
                    }
                }
            }
        }
    }

    pub fn intersect_unique_types<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason_op: &Reason,
        types: Vec<Type>,
    ) -> Type {
        let mut unique: Vec<Type> = Vec::with_capacity(types.len());
        for t in types {
            if !unique
                .iter()
                .any(|u| crate::concrete_type_eq::eq_with_env(cx, env, u, &t))
            {
                unique.push(t);
            }
        }
        match unique.as_slice() {
            [t] => t.dupe(),
            [t0, t1, rest @ ..] => Type::new(TypeInner::IntersectionT(
                reason_op.dupe(),
                inter_rep::make(t0.dupe(), t1.dupe(), rest.iter().duped().collect()),
            )),
            [] => any_t::error(reason_op.dupe()),
        }
    }

    pub fn is_write_lookup_action(action: &LookupAction, up: Option<&Property>) -> bool {
        match action {
            LookupAction::WriteProp(_) => true,
            LookupAction::LookupPropsForSubtyping(_) => {
                up.is_some_and(|p| matches!(property::polarity(p), Polarity::Negative))
            }
            LookupAction::ReadProp(_) | LookupAction::SuperProp(_) | LookupAction::MatchProp(_) => {
                false
            }
        }
    }

    /// Combine candidate indexers when accessed with an `any` key or a key covered by multiple
    /// indexers (union / unresolved tvar):
    /// - For `any` (`require_all == false`), reads and writes succeed if any candidate permits them.
    /// - For union-covered/unresolved keys (`require_all == true`), reads require every candidate
    ///   to be readable (unioning their values) and writes require every candidate to be writable
    ///   (intersecting their values).
    fn union_property_of_dicts<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason_op: &Reason,
        dicts: &[&DictType],
        require_all: bool,
        for_write: bool,
        union_void: impl Fn(Type) -> Type,
    ) -> Property {
        if let [dict] = dicts {
            return single_dict_prop(dict, union_void);
        }
        let readable_values: Vec<Type> = dicts
            .iter()
            .filter(|d| Polarity::compat(d.dict_polarity, Polarity::Positive))
            .map(|d| d.value.dupe())
            .collect();
        let writable_values: Vec<Type> = dicts
            .iter()
            .filter(|d| Polarity::compat(d.dict_polarity, Polarity::Negative))
            .map(|d| d.value.dupe())
            .collect();
        let can_read = if require_all {
            readable_values.len() == dicts.len() && !dicts.is_empty()
        } else {
            !readable_values.is_empty()
        };
        let can_write = if require_all {
            writable_values.len() == dicts.len() && !dicts.is_empty()
        } else {
            !writable_values.is_empty()
        };
        let union_or_any = |vals: Vec<Type>| -> Type {
            if let Some(any) = vals
                .iter()
                .find(|t| matches!(t.deref(), TypeInner::AnyT(_, _)))
            {
                any.dupe()
            } else {
                type_util::union_of_ts(reason_op.dupe(), vals, None)
            }
        };
        let write_type = |cx: &mut Context<'cx>, vals: Vec<Type>| -> Type {
            if require_all {
                intersect_unique_types(cx, env, reason_op, vals)
            } else {
                union_or_any(vals)
            }
        };
        match (can_read, can_write) {
            (true, true) => {
                let read_t = union_void(union_or_any(readable_values));
                let write_t = write_type(cx, writable_values);
                if read_t == write_t {
                    Property::new(PropertyInner::Field(FieldData {
                        extra_locs: None,
                        key_loc: None,
                        type_: read_t,
                        polarity: Polarity::Neutral,
                        optional: false,
                    }))
                } else {
                    Property::new(PropertyInner::GetSet(std::rc::Rc::new(GetSetData {
                        get_key_loc: None,
                        get_type: read_t,
                        set_key_loc: None,
                        set_type: write_t,
                    })))
                }
            }
            (true, false) => Property::new(PropertyInner::Field(FieldData {
                extra_locs: None,
                key_loc: None,
                type_: union_void(union_or_any(readable_values)),
                polarity: Polarity::Positive,
                optional: false,
            })),
            (false, true) => Property::new(PropertyInner::Field(FieldData {
                extra_locs: None,
                key_loc: None,
                type_: write_type(cx, writable_values),
                polarity: Polarity::Negative,
                optional: false,
            })),
            (false, false) => {
                if dicts.is_empty() {
                    error_indexer_property(reason_op)
                } else {
                    Property::new(PropertyInner::Field(FieldData {
                        extra_locs: None,
                        key_loc: None,
                        type_: any_t::error(reason_op.dupe()),
                        polarity: if for_write {
                            Polarity::Positive
                        } else {
                            Polarity::Negative
                        },
                        optional: false,
                    }))
                }
            }
        }
    }

    /// Combine one or more matching indexers into the resulting `Property` for a read or write.
    pub fn property_of_dicts<'cx>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason_op: &Reason,
        dicts: &[&DictType],
        union_void: impl Fn(Type) -> Type,
    ) -> Property {
        if let [dict] = dicts {
            return single_dict_prop(dict, union_void);
        }
        let readable_values: Vec<Type> = dicts
            .iter()
            .filter(|d| Polarity::compat(d.dict_polarity, Polarity::Positive))
            .map(|d| d.value.dupe())
            .collect();
        let all_readable = readable_values.len() == dicts.len();
        let all_writable = dicts
            .iter()
            .all(|d| Polarity::compat(d.dict_polarity, Polarity::Negative));
        let all_values: Vec<Type> = dicts.iter().map(|d| d.value.dupe()).collect();
        match (!readable_values.is_empty(), all_readable, all_writable) {
            (true, true, true) => Property::new(PropertyInner::Field(FieldData {
                extra_locs: None,
                key_loc: None,
                type_: union_void(intersect_unique_types(cx, env, reason_op, all_values)),
                polarity: Polarity::Neutral,
                optional: false,
            })),
            (true, _, false) => Property::new(PropertyInner::Field(FieldData {
                extra_locs: None,
                key_loc: None,
                type_: union_void(intersect_unique_types(cx, env, reason_op, readable_values)),
                polarity: Polarity::Positive,
                optional: false,
            })),
            (false, _, true) => Property::new(PropertyInner::Field(FieldData {
                extra_locs: None,
                key_loc: None,
                type_: intersect_unique_types(cx, env, reason_op, all_values),
                polarity: Polarity::Negative,
                optional: false,
            })),
            (true, false, true) => {
                Property::new(PropertyInner::GetSet(std::rc::Rc::new(GetSetData {
                    get_key_loc: None,
                    get_type: union_void(intersect_unique_types(
                        cx,
                        env,
                        reason_op,
                        readable_values,
                    )),
                    set_key_loc: None,
                    set_type: intersect_unique_types(cx, env, reason_op, all_values),
                })))
            }
            (false, _, false) => error_indexer_property(reason_op),
        }
    }

    /// Merge two deferred indexer fallbacks encountered along an inheritance chain.
    /// More specific indexer keys win regardless of inheritance order; equal keys keep the
    /// closer (`existing`) candidate; incomparable overlapping keys intersect.
    pub fn merge_indexer_fallbacks<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        reason_op: &Reason,
        existing: Option<Box<IndexerFallbackData>>,
        candidate: Option<Box<IndexerFallbackData>>,
    ) -> Result<Option<Box<IndexerFallbackData>>, FlowJsException> {
        let (existing, candidate) = match (existing, candidate) {
            (Some(e), Some(c)) => (e, c),
            (e, c) => return Ok(e.or(c)),
        };
        if existing.dicts.is_empty() || candidate.dicts.is_empty() {
            return Ok(Some(existing));
        }
        // Build combined list, omitting candidate dicts whose key is equivalent to an existing
        // (closer) dict's key so a derived interface overrides a base interface's same-key dict.
        let mut combined: Vec<DictType> = existing.dicts.to_vec();
        let prev_len = combined.len();
        let mut is_sub = |a: &Type, b: &Type| -> Result<bool, FlowJsException> {
            match F::key_overlaps_with_indexer() {
                Some(check) => Ok(check(cx, env, a, b)?),
                None => Ok(super::annot_key_subtype(a, b)),
            }
        };
        for cand_d in candidate.dicts.iter() {
            let mut shadowed_same_key = false;
            for exist_d in &combined[..prev_len] {
                if super::indexer_key_subtype(&cand_d.key, &exist_d.key, &mut is_sub)?
                    && super::indexer_key_subtype(&exist_d.key, &cand_d.key, &mut is_sub)?
                {
                    shadowed_same_key = true;
                    break;
                }
            }
            if !shadowed_same_key {
                combined.push(cand_d.dupe());
            }
        }
        let refs: Vec<&DictType> = combined.iter().collect();
        let specific: Vec<DictType> = super::most_specific_dicts(refs, &mut is_sub)?
            .into_iter()
            .duped()
            .collect();
        let any_from_existing = specific
            .iter()
            .any(|d| existing.dicts.iter().any(|ed| ed == d));
        let any_from_candidate = specific
            .iter()
            .any(|d| candidate.dicts.iter().any(|cd| cd == d));
        if any_from_existing && !any_from_candidate {
            return Ok(Some(existing));
        }
        if any_from_candidate && !any_from_existing {
            return Ok(Some(candidate));
        }
        let specific_refs: Vec<&DictType> = specific.iter().collect();
        let property = property_of_dicts(cx, env, reason_op, &specific_refs, |t| t);
        Ok(Some(Box::new(IndexerFallbackData {
            property,
            dicts: specific.into(),
            obj: existing.obj,
            strictness_kind: existing.strictness_kind.join(candidate.strictness_kind),
            suppress_missing_error: existing.suppress_missing_error
                || candidate.suppress_missing_error,
        })))
    }

    fn error_indexer_property(reason_op: &Reason) -> Property {
        Property::new(PropertyInner::Field(FieldData {
            extra_locs: None,
            key_loc: None,
            type_: any_t::error(reason_op.dupe()),
            polarity: Polarity::Neutral,
            optional: false,
        }))
    }

    pub fn get_instance_prop<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: &DepthTrace,
        use_op: &UseOp,
        ignore_dicts: bool,
        for_write: bool,
        inst: &InstType,
        propref: &PropRef,
        reason_op: &Reason,
    ) -> Result<Option<(Property, PropertySource)>, FlowJsException> {
        Ok(get_instance_prop_with_dicts::<F>(
            cx,
            env,
            trace,
            use_op,
            ignore_dicts,
            for_write,
            inst,
            propref,
            reason_op,
        )?
        .map(|(prop, source, _)| (prop, source)))
    }

    fn single_dict_prop(dict: &DictType, transform_value: impl FnOnce(Type) -> Type) -> Property {
        Property::new(PropertyInner::Field(FieldData {
            extra_locs: None,
            key_loc: dict.entry_loc.dupe(),
            type_: transform_value(dict.value.dupe()),
            polarity: dict.dict_polarity,
            optional: false,
        }))
    }

    fn resolve_multi_dict_prop<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: &DepthTrace,
        use_op: &UseOp,
        reason_op: &Reason,
        dicts: &[DictType],
        key_t: &Type,
        for_write: bool,
        error_on_no_match: bool,
        check_specific_key: bool,
        transform_value: impl Fn(Type) -> Type,
    ) -> Result<Option<(Property, Vec<DictType>)>, FlowJsException> {
        match match_dicts_for_key::<F>(cx, env, dicts, key_t)? {
            MatchedDicts::NoMatch => {
                if !error_on_no_match {
                    return Ok(None);
                }
                let expected = super::union_of_dict_keys(reason_op.dupe(), dicts);
                F::dict_read_check(cx, env, *trace, use_op, (key_t, &expected))?;
                Ok(Some((error_indexer_property(reason_op), Vec::new())))
            }
            MatchedDicts::Specific(matched) => {
                if check_specific_key {
                    for d in &matched {
                        F::dict_read_check(cx, env, *trace, use_op, (key_t, &d.key))?;
                    }
                }
                let prop = property_of_dicts(cx, env, reason_op, &matched, transform_value);
                Ok(Some((prop, matched.into_iter().duped().collect())))
            }
            MatchedDicts::AnyKey => {
                let all: Vec<&DictType> = dicts.iter().collect();
                let prop = union_property_of_dicts(
                    cx,
                    env,
                    reason_op,
                    &all,
                    false,
                    for_write,
                    transform_value,
                );
                Ok(Some((prop, Vec::new())))
            }
            MatchedDicts::Unresolved(candidates) | MatchedDicts::CoveredByUnion(candidates) => {
                let expected = type_util::union_of_ts(
                    reason_op.dupe(),
                    candidates.iter().map(|d| d.key.dupe()).collect(),
                    None,
                );
                F::dict_read_check(cx, env, *trace, use_op, (key_t, &expected))?;
                let prop = union_property_of_dicts(
                    cx,
                    env,
                    reason_op,
                    &candidates,
                    true,
                    for_write,
                    transform_value,
                );
                Ok(Some((prop, Vec::new())))
            }
        }
    }

    fn get_instance_prop_with_dicts<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: &DepthTrace,
        use_op: &UseOp,
        ignore_dicts: bool,
        for_write: bool,
        inst: &InstType,
        propref: &PropRef,
        reason_op: &Reason,
    ) -> Result<Option<(Property, PropertySource, Vec<DictType>)>, FlowJsException> {
        let named_prop = match propref {
            PropRef::Named { name, .. } => match &inst.inst_kind {
                // A class's `constructor` method is its constructor, not a member.
                InstanceKind::ClassKind | InstanceKind::RecordKind { .. }
                    if name.matches_str("constructor") =>
                {
                    cx.get_prop(inst.own_props.dupe(), name)
                }
                _ => cx
                    .get_prop(inst.own_props.dupe(), name)
                    .or_else(|| cx.get_prop(inst.proto_props.dupe(), name)),
            },
            PropRef::Constructor(_) => super::instance_constructor(cx, inst),
            PropRef::Computed { .. } => None,
        };
        if let Some(prop) = named_prop {
            return Ok(Some((
                prop,
                PropertySource::PropertyMapProperty,
                Vec::new(),
            )));
        }
        let dicts = instance_dicts_for_prop(cx, inst, propref);
        match (propref, dicts) {
            (_, []) => Ok(None),
            (
                PropRef::Named {
                    name,
                    from_indexed_access: true,
                    ..
                },
                [dict],
            ) if !ignore_dicts => {
                F::dict_read_check(
                    cx,
                    env,
                    *trace,
                    use_op,
                    (
                        &type_of_key_name_with_env(env, name.dupe(), reason_op),
                        &dict.key,
                    ),
                )?;
                Ok(Some((
                    single_dict_prop(dict, |t| t),
                    PropertySource::IndexerProperty,
                    vec![dict.dupe()],
                )))
            }
            (
                PropRef::Named {
                    name,
                    from_indexed_access: true,
                    ..
                },
                dicts,
            ) if !ignore_dicts => {
                let key_t = type_of_key_name_with_env(env, name.dupe(), reason_op);
                Ok(resolve_multi_dict_prop::<F>(
                    cx,
                    env,
                    trace,
                    use_op,
                    reason_op,
                    dicts,
                    &key_t,
                    for_write,
                    true,
                    false,
                    |t| t,
                )?
                .map(|(prop, matched)| (prop, PropertySource::IndexerProperty, matched)))
            }
            (
                PropRef::Named {
                    name,
                    from_indexed_access: false,
                    ..
                },
                [dict],
            ) => {
                // Unlike an object indexer, this does not answer the access here: an
                // indexer declared on an earlier `extends` branch must not shadow a
                // property declared on a later one, so the candidate is held back until
                // the whole chain has been searched. See `IndexerFallbackData`.
                if !named_prop_matches_indexer::<F>(
                    cx, env, trace, use_op, name, reason_op, &dict.key,
                )? {
                    return Ok(None);
                }
                Ok(Some((
                    single_dict_prop(dict, |t| t),
                    PropertySource::IndexerProperty,
                    vec![dict.dupe()],
                )))
            }
            (
                PropRef::Named {
                    name,
                    from_indexed_access: false,
                    ..
                },
                dicts,
            ) => {
                let key_t = type_of_key_name_with_env(env, name.dupe(), reason_op);
                Ok(resolve_multi_dict_prop::<F>(
                    cx,
                    env,
                    trace,
                    use_op,
                    reason_op,
                    dicts,
                    &key_t,
                    for_write,
                    false,
                    false,
                    |t| t,
                )?
                .map(|(prop, matched)| (prop, PropertySource::IndexerProperty, matched)))
            }
            (PropRef::Computed { type_: k, .. }, [dict]) if !ignore_dicts => {
                F::dict_read_check(cx, env, *trace, use_op, (k, &dict.key))?;
                Ok(Some((
                    single_dict_prop(dict, |t| t),
                    PropertySource::IndexerProperty,
                    vec![dict.dupe()],
                )))
            }
            (PropRef::Computed { type_: k, .. }, dicts) if !ignore_dicts => {
                Ok(resolve_multi_dict_prop::<F>(
                    cx,
                    env,
                    trace,
                    use_op,
                    reason_op,
                    dicts,
                    k,
                    for_write,
                    true,
                    false,
                    |t| t,
                )?
                .map(|(prop, matched)| (prop, PropertySource::IndexerProperty, matched)))
            }
            _ => Ok(None),
        }
    }

    /// Controls which indexer matches may be carried along a prototype-chain lookup.
    #[derive(Clone, Copy)]
    pub enum IndexerFallbackMode {
        /// Do not carry an indexer match.
        Disabled,
        /// Carry indexers matched by property access syntax.
        PropertyAccess,
        /// Carry indexers matched by property or indexed access syntax.
        PropertyAndIndexedAccess,
    }

    /// Like [`get_instance_prop`], but for a lookup that will continue up the prototype
    /// chain. An indexer that matched a named access may be returned separately so that an
    /// inherited declaration can take precedence over it.
    pub fn get_instance_prop_for_lookup<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: &DepthTrace,
        use_op: &UseOp,
        ignore_dicts: bool,
        has_existing_fallback: bool,
        for_write: bool,
        inst: &InstType,
        propref: &PropRef,
        reason_op: &Reason,
        indexer_fallback_mode: IndexerFallbackMode,
        obj: &Type,
        access_strictness_kind: TypeStrictnessKind,
    ) -> Result<
        (
            Option<(Property, PropertySource)>,
            Option<Box<IndexerFallbackData>>,
        ),
        FlowJsException,
    > {
        let defer_indexed_access = matches!(
            (indexer_fallback_mode, propref),
            (
                IndexerFallbackMode::PropertyAndIndexedAccess,
                PropRef::Named {
                    from_indexed_access: true,
                    ..
                } | PropRef::Computed { .. }
            )
        );
        let mut property = get_instance_prop_with_dicts::<F>(
            cx,
            env,
            trace,
            use_op,
            ignore_dicts || defer_indexed_access,
            for_write,
            inst,
            propref,
            reason_op,
        )?;
        if property.is_none() && defer_indexed_access {
            let dicts = instance_dicts_for_prop(cx, inst, propref);
            match dicts {
                [] => {}
                [dict] => {
                    let matches_indexer = match propref {
                        PropRef::Named { name, .. } => named_prop_matches_indexer::<F>(
                            cx, env, trace, use_op, name, reason_op, &dict.key,
                        )?,
                        PropRef::Computed { type_: prop, .. } => {
                            computed_prop_matches_indexer::<F>(
                                cx, env, trace, use_op, prop, &dict.key,
                            )?
                        }
                        PropRef::Constructor(_) => false,
                    };
                    if matches_indexer {
                        property = Some((
                            single_dict_prop(dict, |t| t),
                            PropertySource::IndexerProperty,
                            vec![dict.dupe()],
                        ));
                    } else if !ignore_dicts {
                        let property = get_instance_prop::<F>(
                            cx, env, trace, use_op, false, for_write, inst, propref, reason_op,
                        )?;
                        return Ok((property, None));
                    }
                }
                dicts => {
                    let key_t = match propref {
                        PropRef::Named { name, .. } => {
                            Some(type_of_key_name_with_env(env, name.dupe(), reason_op))
                        }
                        PropRef::Computed { type_: prop, .. } => Some(prop.dupe()),
                        PropRef::Constructor(_) => None,
                    };
                    let matched = match &key_t {
                        Some(k) => match_dicts_for_key::<F>(cx, env, dicts, k)?,
                        None => MatchedDicts::NoMatch,
                    };
                    match matched {
                        MatchedDicts::Specific(matched) => {
                            property = Some((
                                property_of_dicts(cx, env, reason_op, &matched, |t| t),
                                PropertySource::IndexerProperty,
                                matched.into_iter().duped().collect(),
                            ));
                        }
                        MatchedDicts::AnyKey => {
                            if !has_existing_fallback {
                                let all: Vec<&DictType> = dicts.iter().collect();
                                property = Some((
                                    union_property_of_dicts(
                                        cx,
                                        env,
                                        reason_op,
                                        &all,
                                        false,
                                        for_write,
                                        |t| t,
                                    ),
                                    PropertySource::IndexerProperty,
                                    Vec::new(),
                                ));
                            }
                        }
                        MatchedDicts::CoveredByUnion(candidates) => {
                            if !has_existing_fallback {
                                property = Some((
                                    union_property_of_dicts(
                                        cx,
                                        env,
                                        reason_op,
                                        &candidates,
                                        true,
                                        for_write,
                                        |t| t,
                                    ),
                                    PropertySource::IndexerProperty,
                                    Vec::new(),
                                ));
                            }
                        }
                        MatchedDicts::Unresolved(candidates) => {
                            if !ignore_dicts {
                                let property = get_instance_prop::<F>(
                                    cx, env, trace, use_op, false, for_write, inst, propref,
                                    reason_op,
                                )?;
                                return Ok((property, None));
                            }
                            if !has_existing_fallback {
                                if let Some(k) = &key_t {
                                    let expected = type_util::union_of_ts(
                                        reason_op.dupe(),
                                        candidates.iter().map(|d| d.key.dupe()).collect(),
                                        None,
                                    );
                                    F::dict_read_check(cx, env, *trace, use_op, (k, &expected))?;
                                }
                                property = Some((
                                    union_property_of_dicts(
                                        cx,
                                        env,
                                        reason_op,
                                        &candidates,
                                        true,
                                        for_write,
                                        |t| t,
                                    ),
                                    PropertySource::IndexerProperty,
                                    Vec::new(),
                                ));
                            }
                        }
                        MatchedDicts::NoMatch => {
                            if !ignore_dicts {
                                let property = get_instance_prop::<F>(
                                    cx, env, trace, use_op, false, for_write, inst, propref,
                                    reason_op,
                                )?;
                                return Ok((property, None));
                            }
                        }
                    }
                }
            }
        }

        let Some((property, PropertySource::IndexerProperty, matched_dicts)) = property else {
            return Ok((property.map(|(p, s, _)| (p, s)), None));
        };
        let defer_property_access = matches!(
            (indexer_fallback_mode, propref),
            (
                IndexerFallbackMode::PropertyAccess | IndexerFallbackMode::PropertyAndIndexedAccess,
                PropRef::Named {
                    from_indexed_access: false,
                    ..
                }
            )
        );
        if !defer_indexed_access && !defer_property_access {
            if matches!(
                (indexer_fallback_mode, propref),
                (
                    IndexerFallbackMode::Disabled,
                    PropRef::Named {
                        from_indexed_access: false,
                        ..
                    }
                )
            ) {
                return Ok((None, None));
            }
            return Ok((Some((property, PropertySource::IndexerProperty)), None));
        }

        Ok((
            None,
            Some(Box::new(IndexerFallbackData {
                property,
                dicts: matched_dicts.into(),
                obj: obj.dupe(),
                strictness_kind: inst.strictness_kind,
                // The access is TS-related when either side is: the interface was declared
                // under TS semantics, or the access itself is written in a TS file.
                suppress_missing_error: inst
                    .strictness_kind
                    .join(access_strictness_kind)
                    .is_typescript_loose(),
            })),
        ))
    }

    pub fn read_instance_prop<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: &DepthTrace,
        use_op: &UseOp,
        instance_t: &Type,
        id: Option<i32>,
        method_accessible: bool,
        super_t: Type,
        lookup_kind: LookupKind,
        _hint: &type_::LazyHintT<Cx>,
        _skip_optional: bool,
        inst: &InstType,
        propref: &PropRef,
        reason_op: &Reason,
        access_strictness_kind: TypeStrictnessKind,
    ) -> Result<F::R, FlowJsException> {
        let (property, indexer_fallback) = get_instance_prop_for_lookup::<F>(
            cx,
            env,
            trace,
            use_op,
            true,
            false,
            false,
            inst,
            propref,
            reason_op,
            IndexerFallbackMode::PropertyAndIndexedAccess,
            instance_t,
            access_strictness_kind,
        )?;
        if let Some(id) = id
            && (property.is_some() || indexer_fallback.is_some())
        {
            cx.test_prop_hit(id);
        }
        if let Some((p, _target_kind)) = property {
            let p = method_property_for_read(method_accessible, p);
            return perform_read_prop_action::<F>(
                cx,
                env,
                trace,
                use_op.dupe(),
                propref,
                property::property_type(&p),
                reason_op,
                &inst.inst_react_dro,
            );
        }
        let super_t = match name_of_propref(propref) {
            Some(name) if is_munged_prop_name(cx, &name) => {
                Type::new(TypeInner::ObjProtoT(reason_of_t(&super_t).dupe()))
            }
            _ => super_t,
        };
        let ids: FlowOrdSet<_> = [inst.own_props.dupe(), inst.proto_props.dupe()]
            .into_iter()
            .collect();
        F::cg_lookup(
            cx,
            env,
            *trace,
            instance_t.dupe(),
            method_accessible,
            super_t,
            CgLookupArgs {
                reason_op: reason_op.dupe(),
                lookup_kind,
                indexer_fallback,
                propref: propref.clone(),
                use_op: use_op.dupe(),
                ids,
                chain: [ChainLink::of_instance(inst)].into_iter().collect(),
                ignore_dicts: true,
                access_strictness_kind,
            },
        )
    }

    pub fn on_enum_object_t<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: &DepthTrace,
        enum_object_t: Type,
        enum_value_t: Type,
        enum_info: &type_::EnumConcreteInfo,
        access: &(UseOp, Reason, Option<i32>, (Reason, Name)),
        access_strictness_kind: TypeStrictnessKind,
    ) -> Result<F::R, FlowJsException> {
        let (_, access_reason, _, (prop_reason, member_name)) = access;
        let type_::EnumConcreteInfoInner {
            enum_name,
            members,
            representation_t,
            ..
        } = enum_info.deref();
        let error_invalid_access = |cx: &mut Context<'cx>,
                                    suggestion: Option<FlowSmolStr>|
         -> Result<F::R, FlowJsException> {
            add_output_with_env(
                cx,
                env,
                flow_typing_errors::error_message::ErrorMessage::EEnumError(
                    flow_typing_errors::error_message::EnumErrorKind::EnumInvalidMemberAccess(
                        Box::new(EnumInvalidMemberAccessData {
                            member: EnumMemberAccess::Named {
                                name: member_name.dupe(),
                                suggestion,
                            },
                            member_loc: prop_reason.loc().dupe(),
                            enum_: EnumReferenceData {
                                loc: type_util::loc_of_t(&enum_object_t).dupe(),
                                name: Some(enum_name.dupe()),
                            },
                        }),
                    ),
                ),
            )?;
            F::return_(
                cx,
                env,
                unknown_use(),
                *trace,
                any_t::error(access_reason.dupe()),
            )
        };
        // We guarantee in the parser that enum member names won't start with lowercase
        // "a" through "z", these are reserved for methods.
        let is_valid_member_name =
            |name: &str| -> bool { name.is_empty() || !name.as_bytes()[0].is_ascii_lowercase() };
        match member_name.as_str_opt() {
            Some(name) if is_valid_member_name(name) => {
                if members.contains_key(name) {
                    F::return_(cx, env, unknown_use(), *trace, enum_value_t.dupe())
                } else {
                    let keys_owned: Vec<_> = members.keys().map(|k| k.dupe()).collect();
                    let keys: Vec<&flow_data_structure_wrapper::smol_str::FlowSmolStr> =
                        keys_owned.iter().collect();
                    let suggestion = typo_suggestion(&keys, name);
                    error_invalid_access(cx, suggestion)
                }
            }
            _ => {
                let t = enum_proto(
                    cx,
                    env,
                    access_reason.dupe(),
                    enum_object_t.dupe(),
                    enum_value_t.dupe(),
                    representation_t.dupe(),
                );
                F::cg_get_prop(cx, env, *trace, t, access.clone(), access_strictness_kind)
            }
        }
    }

    pub fn on_array_length<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: &DepthTrace,
        reason: Reason,
        inexact: bool,
        arity: (i32, i32),
    ) -> Result<F::R, FlowJsException> {
        // Use definition as the reason for the length, as this is
        // the actual location where the length is in fact set.
        let t = type_util::tuple_length(reason, inexact, arity.0, arity.1);
        F::return_(cx, env, unknown_use(), *trace, t)
    }

    // Under no_unchecked_indexed_access=true, indexed access on computed props should include void.
    // However, get_obj_prop might be called in other contexts where union with void doesn't make sense.
    // e.g. indexed access type or write `obj[foo] = ...`
    //
    // never_union_void_on_computed_prop_access is the flag to disable the union void behavior.
    pub fn get_obj_prop<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: &DepthTrace,
        use_op: &UseOp,
        skip_optional: bool,
        never_union_void_on_computed_prop_access: bool,
        for_write: bool,
        ignore_dicts: bool,
        o: &ObjType,
        propref: &PropRef,
        reason_op: &Reason,
    ) -> Result<Option<(Property, PropertySource)>, FlowJsException> {
        let named_prop = match propref {
            PropRef::Named { name, .. } => cx.get_prop(o.props_tmap.dupe(), name),
            // An object isn't a class instance, so it has no class constructor.
            PropRef::Computed { .. } | PropRef::Constructor(_) => None,
        };
        let no_unchecked_indexed_access = cx.no_unchecked_indexed_access();
        let union_void_if_instructed = |t: Type| -> Type {
            if no_unchecked_indexed_access && !never_union_void_on_computed_prop_access {
                let r = reason_of_t(&t).dupe();
                Type::new(TypeInner::UnionT(
                    r.dupe(),
                    union_rep::make(
                        None,
                        union_rep::UnionKind::UnknownKind,
                        t,
                        void::why(r),
                        vec![].into(),
                    ),
                ))
            } else {
                t
            }
        };
        if let Some(prop) = named_prop {
            // Property exists on this property map
            let prop = match prop.deref() {
                PropertyInner::Field(field) if skip_optional && field.optional => {
                    Property::new(PropertyInner::Field(FieldData {
                        optional: false,
                        ..field.dupe()
                    }))
                }
                PropertyInner::Method {
                    key_loc,
                    type_,
                    optional: true,
                    writable,
                } if skip_optional => Property::new(PropertyInner::Method {
                    key_loc: key_loc.dupe(),
                    type_: type_.dupe(),
                    optional: false,
                    writable: *writable,
                }),
                _ => prop,
            };
            return Ok(Some((prop, PropertySource::PropertyMapProperty)));
        }
        let dicts = obj_type::get_dicts(&o.flags.obj_kind);
        match (propref, dicts) {
            (_, []) => Ok(None),
            (PropRef::Named { name, .. }, [dict]) if !is_dictionary_exempt(name) => {
                // Dictionaries match all property reads whose key fits the indexer
                if !named_prop_matches_indexer::<F>(
                    cx, env, trace, use_op, name, reason_op, &dict.key,
                )? {
                    return Ok(None);
                }
                Ok(Some((
                    single_dict_prop(dict, union_void_if_instructed),
                    PropertySource::IndexerProperty,
                )))
            }
            (PropRef::Named { name, .. }, dicts) if !is_dictionary_exempt(name) => {
                let key_t = type_of_key_name_with_env(env, name.dupe(), reason_op);
                Ok(resolve_multi_dict_prop::<F>(
                    cx,
                    env,
                    trace,
                    use_op,
                    reason_op,
                    dicts,
                    &key_t,
                    for_write,
                    false,
                    false,
                    union_void_if_instructed,
                )?
                .map(|(prop, _)| (prop, PropertySource::IndexerProperty)))
            }
            (PropRef::Computed { type_: k, .. }, [dict]) => {
                if ignore_dicts {
                    if !computed_prop_matches_indexer::<F>(cx, env, trace, use_op, k, &dict.key)? {
                        return Ok(None);
                    }
                } else {
                    F::dict_read_check(cx, env, *trace, use_op, (k, &dict.key))?;
                }
                Ok(Some((
                    single_dict_prop(dict, union_void_if_instructed),
                    PropertySource::IndexerProperty,
                )))
            }
            (PropRef::Computed { type_: k, .. }, dicts) => Ok(resolve_multi_dict_prop::<F>(
                cx,
                env,
                trace,
                use_op,
                reason_op,
                dicts,
                k,
                for_write,
                !ignore_dicts,
                true,
                union_void_if_instructed,
            )?
            .map(|(prop, _)| (prop, PropertySource::IndexerProperty))),
            _ => Ok(None),
        }
    }

    pub fn read_obj_prop<'cx, F: GetPropHelper>(
        cx: &mut Context<'cx>,
        env: &FlowJsEnv,
        trace: &DepthTrace,
        use_op: UseOp,
        from_annot: bool,
        skip_optional: bool,
        o: &ObjType,
        propref: &PropRef,
        reason_obj: Reason,
        reason_op: Reason,
        lookup_info: Option<(i32, LookupDefaultResult)>,
        access_strictness_kind: TypeStrictnessKind,
    ) -> Result<F::R, FlowJsException> {
        let l = Type::new(TypeInner::DefT(
            reason_obj.dupe(),
            DefT::new(DefTInner::ObjT(std::rc::Rc::new(o.clone()))),
        ));
        match get_obj_prop::<F>(
            cx,
            env,
            trace,
            &use_op,
            skip_optional,
            from_annot,
            false,
            false,
            o,
            propref,
            &reason_op,
        )? {
            Some((p, _target_kind)) => {
                if let Some((id, _)) = &lookup_info {
                    cx.test_prop_hit(*id);
                }
                perform_read_prop_action::<F>(
                    cx,
                    env,
                    trace,
                    use_op,
                    propref,
                    property::property_type(&p),
                    &reason_op,
                    &o.flags.react_dro,
                )
            }
            None => match propref {
                PropRef::Named {
                    reason: reason_prop,
                    name: _,
                    from_indexed_access: _,
                }
                | PropRef::Constructor(reason_prop) => {
                    let lookup_kind = match &lookup_info {
                        Some((id, lookup_default_tout))
                            if obj_type::is_exact(&o.flags.obj_kind) =>
                        {
                            let lookup_default = {
                                let r = reason_op.dupe().replace_desc(None);
                                Some((
                                    flow_typing_type::type_::void::make(r),
                                    lookup_default_tout.clone(),
                                ))
                            };
                            LookupKind::NonstrictReturning(Box::new(NonstrictReturningData(
                                lookup_default,
                                Some((*id, (reason_prop.dupe(), l.dupe()))),
                            )))
                        }
                        _ => LookupKind::Strict(l.dupe()),
                    };
                    let data = CgLookupArgs {
                        reason_op,
                        lookup_kind,
                        // Objects resolve a named access through their own indexer
                        // immediately, so there is never anything to defer here.
                        indexer_fallback: None,
                        propref: propref.clone(),
                        use_op,
                        ids: [o.props_tmap.dupe()].into_iter().collect(),
                        chain: [ChainLink::of_object(&o.props_tmap)].into_iter().collect(),
                        ignore_dicts: false,
                        access_strictness_kind,
                    };
                    F::cg_lookup(cx, env, *trace, l, true, o.proto_t.dupe(), data)
                }
                PropRef::Computed {
                    reason: reason_prop,
                    type_: elem_t,
                    fallback_loc,
                } => match elem_t.deref() {
                    TypeInner::OpenT(_) => {
                        let loc = reason_prop.loc().dupe();
                        add_output_with_env(
                                cx,
                                env,
                                flow_typing_errors::error_message::ErrorMessage::EInternal(Box::new((
                                    loc,
                                    flow_typing_errors::error_message::InternalError::PropRefComputedOpen,
                                ))),
                            )?;
                        F::error_type(cx, env, *trace, reason_op)
                    }
                    TypeInner::GenericT(deref!(GenericTData { bound, .. })) if matches!(bound.deref(), TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::SingletonStrT { .. })) =>
                    {
                        let loc = reason_prop.loc().dupe();
                        add_output_with_env(
                                cx,
                                env,
                                flow_typing_errors::error_message::ErrorMessage::EInternal(Box::new((
                                    loc,
                                    flow_typing_errors::error_message::InternalError::PropRefComputedLiteral,
                                ))),
                            )?;
                        F::error_type(cx, env, *trace, reason_op)
                    }
                    TypeInner::DefT(_, d)
                        if matches!(d.deref(), DefTInner::SingletonStrT { .. }) =>
                    {
                        let loc = reason_prop.loc().dupe();
                        add_output_with_env(
                                cx,
                                env,
                                flow_typing_errors::error_message::ErrorMessage::EInternal(Box::new((
                                    loc,
                                    flow_typing_errors::error_message::InternalError::PropRefComputedLiteral,
                                ))),
                            )?;
                        F::error_type(cx, env, *trace, reason_op)
                    }
                    TypeInner::GenericT(deref!(GenericTData { bound, .. })) if matches!(bound.deref(), TypeInner::DefT(_, d) if matches!(d.deref(), DefTInner::SingletonNumT { .. })) =>
                    {
                        let kind = InvalidObjKey::NumberNonFinite;
                        add_output_with_env(
                                cx,
                                env,
                                flow_typing_errors::error_message::ErrorMessage::EObjectComputedPropertyAccess(Box::new(EObjectComputedPropertyAccessData {
                                    object: type_reference_with_reason_for_error(&l, reason_obj.dupe()),
                                    property: type_reference_with_reason_for_error(elem_t, reason_prop.dupe()),
                                    fallback_loc: fallback_loc.dupe(),
                                    kind,
                                })),
                            )?;
                        F::error_type(cx, env, *trace, reason_op)
                    }
                    TypeInner::DefT(_, d)
                        if matches!(d.deref(), DefTInner::SingletonNumT { .. }) =>
                    {
                        let kind = InvalidObjKey::NumberNonFinite;
                        add_output_with_env(
                                cx,
                                env,
                                flow_typing_errors::error_message::ErrorMessage::EObjectComputedPropertyAccess(Box::new(EObjectComputedPropertyAccessData {
                                    object: type_reference_with_reason_for_error(&l, reason_obj.dupe()),
                                    property: type_reference_with_reason_for_error(elem_t, reason_prop.dupe()),
                                    fallback_loc: fallback_loc.dupe(),
                                    kind,
                                })),
                            )?;
                        F::error_type(cx, env, *trace, reason_op)
                    }
                    TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_) => F::return_(
                        cx,
                        env,
                        unknown_use(),
                        *trace,
                        any_result(elem_t, reason_op),
                    ),
                    _ => {
                        add_output_with_env(
                                cx,
                                env,
                                flow_typing_errors::error_message::ErrorMessage::EObjectComputedPropertyAccess(Box::new(EObjectComputedPropertyAccessData {
                                    object: type_reference_with_reason_for_error(&l, reason_obj.dupe()),
                                    property: type_reference_with_reason_for_error(elem_t, reason_prop.dupe()),
                                    fallback_loc: fallback_loc.dupe(),
                                    kind: flow_typing_errors::intermediate_error_types::InvalidObjKey::Other,
                                })),
                            )?;
                        F::error_type(cx, env, *trace, reason_op)
                    }
                },
            },
        }
    }
}

// ***************
// * ElemT utils *
// ***************

// See docs GetPropsKit.get_obj_prop for explanation of never_union_void_on_computed_prop_access
pub fn array_elem_check<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    write_action: bool,
    never_union_void_on_computed_prop_access: bool,
    tuple: &Type,
    key_loc: Option<ALoc>,
    l: &Type,
    use_op: UseOp,
    reason: &Reason,
    reason_tup: &Reason,
    arrtype: &flow_typing_type::type_::ArrType,
) -> Result<(Type, bool, UseOp, Option<flow_typing_type::type_::ReactDro>), FlowJsException> {
    use std::ops::Deref;

    use dupe::Dupe;
    use flow_common::polarity::Polarity;
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_type::type_::ArrType;
    use flow_typing_type::type_::ArrayATData;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::ReactDro;
    use flow_typing_type::type_::TupleATData;
    use flow_typing_type::type_::TupleElement;
    use flow_typing_type::type_::VirtualFrameUseOp;
    use flow_typing_type::type_::VirtualUseOp;
    use flow_typing_type::type_::any_t;
    use flow_typing_type::type_::union_rep;
    use flow_typing_type::type_::void;
    use flow_typing_type::type_util::reason_of_t;

    let union_void_if_instructed = |elem_t: Type| -> Type {
        if cx.no_unchecked_indexed_access() && !never_union_void_on_computed_prop_access {
            let r = reason_of_t(&elem_t).dupe();
            let void_t = void::why(r.dupe());
            Type::new(TypeInner::UnionT(
                r,
                union_rep::make(
                    None,
                    union_rep::UnionKind::UnknownKind,
                    elem_t,
                    void_t,
                    vec![].into(),
                ),
            ))
        } else {
            elem_t
        }
    };

    let (elem_t, elements, rest, is_index_restricted, is_tuple, tuple_is_inexact, react_dro): (
        Type,
        Option<std::rc::Rc<[TupleElement]>>,
        Option<TupleElement>,
        bool,
        bool,
        bool,
        Option<ReactDro>,
    ) = match arrtype {
        ArrType::ArrayAT(
            deref!(ArrayATData {
                elem_t,
                tuple_view,
                react_dro,
                ..
            }),
        ) => {
            let elements = tuple_view.as_ref().map(|tv| tv.elements.dupe());
            let elem_t = union_void_if_instructed(elem_t.dupe());
            (
                elem_t,
                elements,
                None,
                false,
                false,
                false,
                react_dro.clone(),
            )
        }
        ArrType::TupleAT(
            deref!(TupleATData {
                elem_t,
                elements,
                arity: _,
                inexact,
                rest,
                react_dro,
                ..
            }),
        ) => {
            let elem_t = union_void_if_instructed(elem_t.dupe());
            // An index past the fixed elements accesses the rest element, which may not exist.
            let rest = rest.as_ref().map(|rest| TupleElement {
                t: if write_action {
                    rest.t.dupe()
                } else {
                    union_void_if_instructed(rest.t.dupe())
                },
                ..rest.clone()
            });
            (
                elem_t,
                Some(elements.dupe()),
                rest,
                true,
                true,
                *inexact,
                react_dro.clone(),
            )
        }
        ArrType::ROArrayAT(
            deref!(ROArrayATData {
                elem_t,
                react_dro,
                ..
            }),
        ) => {
            let elem_t = union_void_if_instructed(elem_t.dupe());
            (elem_t, None, None, true, false, false, react_dro.clone())
        }
    };

    let (can_write_tuple, value, use_op): (bool, Type, UseOp) = match l.deref() {
        TypeInner::DefT(index_reason, def_t) => {
            if let DefTInner::SingletonNumT { value, .. } = def_t.deref() {
                let float_value = value.0;
                match &elements {
                    None => (false, elem_t.dupe(), use_op),
                    Some(elements) => {
                        let index_string =
                            flow_common::js_number::ecma_string_of_float(float_value);

                        match index_string.parse::<i64>() {
                            Ok(index) => {
                                let value_opt = usize::try_from(index)
                                    .ok()
                                    .and_then(|i| elements.get(i).or(rest.as_ref()));

                                match value_opt {
                                    Some(TupleElement {
                                        t,
                                        polarity,
                                        optional,
                                        name,
                                        reason: _,
                                    }) => {
                                        if write_action
                                            && !Polarity::compat(*polarity, Polarity::Negative)
                                        {
                                            add_output_with_env(
                                                cx,
                                                env,
                                                ErrorMessage::ETupleElementNotWritable(Box::new(
                                                    ETupleElementNotWritableData {
                                                        use_op: use_op.dupe(),
                                                        loc: reason.loc().dupe(),
                                                        index_def_loc: reason.loc().dupe(),
                                                        index: index as i32,
                                                        name: name.dupe(),
                                                    },
                                                )),
                                            )?;
                                        } else if !write_action
                                            && !Polarity::compat(*polarity, Polarity::Positive)
                                        {
                                            add_output_with_env(
                                                cx,
                                                env,
                                                ErrorMessage::ETupleElementNotReadable(Box::new(
                                                    ETupleElementNotReadableData {
                                                        use_op: use_op.dupe(),
                                                        loc: reason.loc().dupe(),
                                                        index_def_loc: reason.loc().dupe(),
                                                        index: index as i32,
                                                        name: name.dupe(),
                                                    },
                                                )),
                                            )?;
                                        }

                                        let (t, use_op) = if write_action {
                                            // We don't allowing writing `undefined` to optional tuple elements.
                                            // User can add `| void` to the element type if they want this behavior.
                                            (
                                                t.dupe(),
                                                VirtualUseOp::frame(
                                                    VirtualFrameUseOp::TupleAssignment,
                                                    use_op,
                                                ),
                                            )
                                        } else {
                                            (type_util::slot_value_t(t, *optional), use_op)
                                        };
                                        (true, t, use_op)
                                    }
                                    None => {
                                        if is_tuple {
                                            add_output_with_env(
                                                cx,
                                                env,
                                                ErrorMessage::ETupleOutOfBounds(Box::new(
                                                    ETupleOutOfBoundsData {
                                                        use_op: use_op.dupe(),
                                                        loc: reason.loc().dupe(),
                                                        tuple: type_reference_with_reason_for_error(
                                                            tuple,
                                                            reason_tup.dupe(),
                                                        ),
                                                        inexact: tuple_is_inexact,
                                                        length: elements.len() as i32,
                                                        index: index_string.clone().into(),
                                                    },
                                                )),
                                            )?;
                                            let error_reason =
                                                Reason::new(None, reason.loc().dupe());
                                            (true, any_t::error(error_reason), use_op)
                                        } else {
                                            (true, elem_t.dupe(), use_op)
                                        }
                                    }
                                }
                            }
                            Err(_) => {
                                // not an integer index
                                if is_tuple {
                                    add_output_with_env(
                                        cx,
                                        env,
                                        ErrorMessage::ETupleNonIntegerIndex(Box::new(
                                            ETupleNonIntegerIndexData {
                                                use_op: use_op.dupe(),
                                                loc: key_loc
                                                    .as_ref()
                                                    .unwrap_or_else(|| index_reason.loc())
                                                    .dupe(),
                                                index_def_loc: index_reason.loc().dupe(),
                                                index: index_string.into(),
                                            },
                                        )),
                                    )?;
                                    (true, any_t::error(reason.dupe()), use_op)
                                } else {
                                    (true, elem_t.dupe(), use_op)
                                }
                            }
                        }
                    }
                }
            } else {
                (false, elem_t.dupe(), use_op)
            }
        }
        _ => (false, elem_t.dupe(), use_op),
    };

    if let Some(dro) = &react_dro {
        if write_action {
            add_output_with_env(
                cx,
                env,
                ErrorMessage::EROArrayWrite(
                    reason.loc().dupe(),
                    VirtualUseOp::frame(
                        VirtualFrameUseOp::ReactDeepReadOnly(Box::new((
                            dro.0.dupe(),
                            dro.1.clone(),
                        ))),
                        use_op.dupe(),
                    ),
                ),
            )?;
        }
    }

    if is_index_restricted && !can_write_tuple && write_action {
        let error = match &elements {
            Some(_) => ErrorMessage::ETupleUnsafeWrite {
                loc: reason.loc().dupe(),
                use_op: use_op.dupe(),
            },
            None => ErrorMessage::EROArrayWrite(reason.loc().dupe(), use_op.dupe()),
        };
        add_output_with_env(cx, env, error)?;
    }

    Ok((value, is_tuple, use_op, react_dro))
}

pub fn propref_for_elem_t<'cx>(
    cx: &mut Context<'cx>,
    key_loc: Option<ALoc>,
    l: &Type,
) -> flow_typing_type::type_::PropRef {
    propref_for_elem_t_with_env(cx, &FlowJsEnv::entry(), key_loc, None, l)
}

pub fn propref_for_elem_t_with_env<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    key_loc: Option<ALoc>,
    fallback_loc: Option<ALoc>,
    l: &Type,
) -> flow_typing_type::type_::PropRef {
    use flow_common::js_number::numeric_property_name;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::PropRef;
    use flow_typing_type::type_util::mk_named_prop;

    let key_reason = |reason: &Reason| match &key_loc {
        Some(loc) => flow_common::reason::mk_reason(reason.desc(false).cloned(), loc.dupe()),
        None => reason.dupe(),
    };
    let computed = || PropRef::Computed {
        reason: key_reason(reason_of_t(l)),
        type_: l.dupe(),
        fallback_loc: fallback_loc.dupe(),
    };

    match l.deref() {
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => {
            if let Some(upper_t) = &nominal_type.upper_t {
                if let TypeInner::DefT(_, def) = upper_t.deref() {
                    if let DefTInner::SingletonStrT { value: name, .. } = def.deref() {
                        update_lit_type_from_annot(cx, env, l);
                        let name = Name::new(name.dupe());
                        let reason = key_reason(reason).replace_desc(None);
                        return mk_named_prop(reason, true, name);
                    }
                    if let DefTInner::SingletonNumT { value, .. } = def.deref() {
                        if let Some(name) = numeric_property_name(value.0) {
                            update_lit_type_from_annot(cx, env, l);
                            let name = Name::new(name);
                            let reason = key_reason(reason).replace_desc(None);
                            return mk_named_prop(reason, true, name);
                        }
                    }
                    if let DefTInner::UniqueSymbolT(data) = def.deref() {
                        let name = Name::symbol(data.symbol.dupe());
                        let reason = key_reason(reason).replace_desc(None);
                        return mk_named_prop(reason, true, name);
                    }
                }
            }
            computed()
        }
        TypeInner::GenericT(deref!(GenericTData { bound, reason, .. })) => {
            if let TypeInner::DefT(_, def) = bound.deref() {
                if let DefTInner::SingletonStrT { value: name, .. } = def.deref() {
                    update_lit_type_from_annot(cx, env, l);
                    let name = Name::new(name.dupe());
                    let reason = key_reason(reason).replace_desc(None);
                    return mk_named_prop(reason, true, name);
                }
                if let DefTInner::SingletonNumT { value, .. } = def.deref() {
                    if let Some(name) = numeric_property_name(value.0) {
                        update_lit_type_from_annot(cx, env, l);
                        let name = Name::new(name);
                        let reason = key_reason(reason).replace_desc(None);
                        return mk_named_prop(reason, true, name);
                    }
                }
                if let DefTInner::UniqueSymbolT(data) = def.deref() {
                    let name = Name::symbol(data.symbol.dupe());
                    let reason = key_reason(reason).replace_desc(None);
                    return mk_named_prop(reason, true, name);
                }
            }
            computed()
        }
        TypeInner::DefT(reason, def) => {
            if let DefTInner::SingletonStrT { value: name, .. } = def.deref() {
                update_lit_type_from_annot(cx, env, l);
                let name = Name::new(name.dupe());
                let reason = key_reason(reason).replace_desc(None);
                return mk_named_prop(reason, true, name);
            }
            if let DefTInner::UniqueSymbolT(data) = def.deref() {
                let name = Name::symbol(data.symbol.dupe());
                let reason = key_reason(reason).replace_desc(None);
                return mk_named_prop(reason, true, name);
            }
            if let DefTInner::SingletonNumT { value, .. } = def.deref() {
                if let Some(name) = numeric_property_name(value.0) {
                    update_lit_type_from_annot(cx, env, l);
                    let name = Name::new(name);
                    let reason = key_reason(reason).replace_desc(None);
                    return mk_named_prop(reason, true, name);
                }
            }
            computed()
        }
        _ => computed(),
    }
}

pub fn keylist_of_props(
    env: &FlowJsEnv,
    props: &flow_typing_type::type_::properties::PropertiesMap,
    reason_op: &Reason,
    include_symbols: bool,
) -> Vec<Type> {
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;

    let mut acc = Vec::new();
    for (name, _) in props.iter() {
        // A symbol-typed key has no string spelling. Type-level `keyof`
        // yields it as its `unique symbol` type (matched later by nominal
        // identity), but runtime enumeration (`Object.keys`/`Object.entries`)
        // omits symbol keys, matching JavaScript.
        let Name::Str(name) = name else {
            if include_symbols {
                acc.push(type_of_key_name_with_env(env, name.dupe(), reason_op));
            }
            continue;
        };
        let name = name.dupe();
        let reason = reason_op.dupe().replace_desc(None);
        acc.push(Type::new(TypeInner::DefT(
            reason,
            DefT::new(DefTInner::SingletonStrT {
                from_annot: true,
                value: name,
            }),
        )));
    }
    acc
}

type KeySources = (Vec<properties::Id>, Vec<Type>);

fn empty_key_sources() -> KeySources {
    (Vec::new(), Vec::new())
}

fn append_key_sources(mut left: KeySources, right: KeySources) -> KeySources {
    left.0.extend(right.0);
    left.1.extend(right.1);
    left
}

fn instance_own_key_sources(inst: &InstType) -> KeySources {
    let dict_keys = inst.inst_dicts.iter().map(|dict| dict.key.dupe()).collect();
    (vec![inst.own_props.dupe()], dict_keys)
}

fn ts_instance_key_sources<'cx, E>(
    cx: &mut Context<'cx>,
    concretize: &mut dyn FnMut(&mut Context<'cx>, &Reason, &Type) -> Result<Vec<Type>, E>,
    instance: &InstanceT,
) -> Result<KeySources, E> {
    fn collect_type<'cx, E>(
        cx: &mut Context<'cx>,
        concretize: &mut dyn FnMut(&mut Context<'cx>, &Reason, &Type) -> Result<Vec<Type>, E>,
        seen: &mut BTreeSet<ALocId>,
        t: &Type,
    ) -> Result<KeySources, E> {
        use flow_typing_type::type_util::reason_of_t;

        concretize(cx, reason_of_t(t), t)?
            .into_iter()
            .try_fold(empty_key_sources(), |acc, t| {
                Ok(append_key_sources(
                    acc,
                    collect_concrete(cx, concretize, seen, &t)?,
                ))
            })
    }

    fn collect_concrete<'cx, E>(
        cx: &mut Context<'cx>,
        concretize: &mut dyn FnMut(&mut Context<'cx>, &Reason, &Type) -> Result<Vec<Type>, E>,
        seen: &mut BTreeSet<ALocId>,
        t: &Type,
    ) -> Result<KeySources, E> {
        match t.deref() {
            TypeInner::DefT(_, def_t) => match def_t.deref() {
                DefTInner::InstanceT(instance) => collect_instance(cx, concretize, seen, instance),
                DefTInner::ClassT(t) => collect_type(cx, concretize, seen, t),
                DefTInner::ObjT(obj) => Ok(obj_own_key_sources(obj)),
                _ => Ok(empty_key_sources()),
            },
            TypeInner::ThisInstanceT(deref!(ThisInstanceTData { instance, .. })) => {
                collect_instance(cx, concretize, seen, instance)
            }
            TypeInner::IntersectionT(_, rep) => {
                rep.members_iter().try_fold(empty_key_sources(), |acc, t| {
                    Ok(append_key_sources(
                        acc,
                        collect_type(cx, concretize, seen, t)?,
                    ))
                })
            }
            _ => Ok(empty_key_sources()),
        }
    }

    fn collect_instance<'cx, E>(
        cx: &mut Context<'cx>,
        concretize: &mut dyn FnMut(&mut Context<'cx>, &Reason, &Type) -> Result<Vec<Type>, E>,
        seen: &mut BTreeSet<ALocId>,
        instance: &InstanceT,
    ) -> Result<KeySources, E> {
        if matches!(instance.inst.inst_kind, InstanceKind::RecordKind { .. }) {
            return Ok(empty_key_sources());
        }

        if !seen.insert(instance.inst.class_id.dupe()) {
            return Ok(empty_key_sources());
        }

        // TS `keyof` also sees methods, which interfaces and classes keep in their proto props. Like
        // the object kit, it counts the methods of a class only when the class is declared in
        // TypeScript. A class's proto props also hold its constructor, which is not a member of
        // its instances.
        let (mut prop_ids, dict_keys) = instance_own_key_sources(&instance.inst);
        match instance.inst.inst_kind {
            InstanceKind::InterfaceKind { .. } => prop_ids.push(instance.inst.proto_props.dupe()),
            InstanceKind::ClassKind if instance.inst.strictness_kind.is_typescript_loose() => {
                let mut props = cx.find_props(instance.inst.proto_props.dupe());
                props.remove(&Name::new(FlowSmolStr::new_inline("constructor")));
                prop_ids.push(cx.generate_property_map(props));
            }
            InstanceKind::ClassKind | InstanceKind::RecordKind { .. } => {}
        }
        let super_sources = collect_type(cx, concretize, seen, &instance.super_)?;
        Ok(append_key_sources((prop_ids, dict_keys), super_sources))
    }

    let mut seen = BTreeSet::new();
    collect_instance(cx, concretize, &mut seen, instance)
}

/// Returns property maps and dictionary key types that contribute to `keyof`/`$Keys`
/// for an instance type.
///
/// TS `keyof` sees methods and inherited members, Flow `$Keys` sees only own properties. The
/// choice is keyed on where the class or interface was *declared*, not on the file being checked:
/// `keyof` resolves lazily, so a `.d.ts` interface is almost always keyed from a `.js` consumer.
pub fn key_sources_of_instance_t<'cx, E>(
    cx: &mut Context<'cx>,
    mut concretize: impl FnMut(&mut Context<'cx>, &Reason, &Type) -> Result<Vec<Type>, E>,
    instance: &InstanceT,
) -> Result<KeySources, E> {
    if instance.inst.strictness_kind.is_typescript_loose()
        && matches!(
            instance.inst.inst_kind,
            InstanceKind::InterfaceKind { .. } | InstanceKind::ClassKind
        )
    {
        ts_instance_key_sources(cx, &mut concretize, instance)
    } else {
        Ok(instance_own_key_sources(&instance.inst))
    }
}

fn obj_own_key_sources(obj: &ObjType) -> KeySources {
    let dict_keys = crate::obj_type::get_dicts(&obj.flags.obj_kind)
        .iter()
        .map(|dict| dict.key.dupe())
        .collect();
    (vec![obj.props_tmap.dupe()], dict_keys)
}

/// The superclass instance type of `statics` when they are the statics of a TypeScript class
/// with a superclass. Such statics have the superclass's `ClassT` as their proto.
pub fn ts_superclass_of_statics(statics: &ObjType) -> Option<&Type> {
    if !statics.strictness_kind.is_typescript_loose() {
        return None;
    }
    match statics.proto_t.deref() {
        TypeInner::DefT(_, def_t) => match def_t.deref() {
            DefTInner::ClassT(instance) => Some(instance),
            _ => None,
        },
        _ => None,
    }
}

fn ts_class_statics_key_sources<E>(
    concretize: &mut dyn FnMut(&Reason, &Type) -> Result<Vec<Type>, E>,
    statics: &ObjType,
) -> Result<KeySources, E> {
    fn collect_statics<E>(
        concretize: &mut dyn FnMut(&Reason, &Type) -> Result<Vec<Type>, E>,
        seen: &mut BTreeSet<ALocId>,
        statics: &ObjType,
    ) -> Result<KeySources, E> {
        let own_sources = obj_own_key_sources(statics);
        let Some(super_instance) = ts_superclass_of_statics(statics) else {
            return Ok(own_sources);
        };
        let super_sources = collect_superclass(concretize, seen, super_instance)?;
        Ok(append_key_sources(own_sources, super_sources))
    }

    fn collect_superclass<E>(
        concretize: &mut dyn FnMut(&Reason, &Type) -> Result<Vec<Type>, E>,
        seen: &mut BTreeSet<ALocId>,
        t: &Type,
    ) -> Result<KeySources, E> {
        use flow_typing_type::type_util::reason_of_t;

        concretize(reason_of_t(t), t)?
            .into_iter()
            .try_fold(empty_key_sources(), |acc, t| {
                let instance = match t.deref() {
                    TypeInner::DefT(_, def_t) => match def_t.deref() {
                        DefTInner::InstanceT(instance) => instance,
                        _ => return Ok(acc),
                    },
                    TypeInner::ThisInstanceT(deref!(ThisInstanceTData { instance, .. })) => {
                        instance
                    }
                    _ => return Ok(acc),
                };
                if !seen.insert(instance.inst.class_id.dupe()) {
                    return Ok(acc);
                }
                concretize(reason_of_t(&instance.static_), &instance.static_)?
                    .into_iter()
                    .try_fold(acc, |acc, t| match t.deref() {
                        TypeInner::DefT(_, def_t) => match def_t.deref() {
                            DefTInner::ObjT(statics) => Ok(append_key_sources(
                                acc,
                                collect_statics(concretize, seen, statics)?,
                            )),
                            _ => Ok(acc),
                        },
                        _ => Ok(acc),
                    })
            })
    }

    let mut seen = BTreeSet::new();
    collect_statics(concretize, &mut seen, statics)
}

/// Returns property maps and dictionary key types that contribute to `keyof`/`$Keys`
/// for an object type.
///
/// The statics of a TS class have its superclass as their proto, and TS `keyof` sees the
/// statics they inherit from it, as it sees the members an interface inherits.
pub fn key_sources_of_obj_t<E>(
    mut concretize: impl FnMut(&Reason, &Type) -> Result<Vec<Type>, E>,
    obj: &ObjType,
) -> Result<KeySources, E> {
    if ts_superclass_of_statics(obj).is_some() {
        ts_class_statics_key_sources(&mut concretize, obj)
    } else {
        Ok(obj_own_key_sources(obj))
    }
}

pub fn keylist_of_prop_ids(
    cx: &mut Context<'_>,
    env: &FlowJsEnv,
    prop_ids: &[properties::Id],
    reason_op: &Reason,
    include_symbols: bool,
) -> Vec<Type> {
    prop_ids
        .iter()
        .flat_map(|id| keylist_of_props(env, &cx.find_props(id.dupe()), reason_op, include_symbols))
        .collect()
}

pub enum ConcreteKeys {
    Sources {
        keylist: Vec<Type>,
        dict_keys: Vec<Type>,
    },
    Type(Type),
    /// A union collapsed to a single member whose keys are handled by the caller's fallback.
    Single(Type),
    Other,
}

fn is_empty_type_level_keys(t: &Type) -> bool {
    matches!(
        t.deref(),
        TypeInner::DefT(
            _,
            deref!(
                DefTInner::VoidT(_)
                    | DefTInner::TsVoidT
                    | DefTInner::NullT(_)
                    | DefTInner::MixedT(_, _)
            )
        )
    )
}

fn needs_union_member_resolution(t: &Type) -> bool {
    matches!(
        t.deref(),
        TypeInner::UnionT(..)
            | TypeInner::OpenT(_)
            | TypeInner::EvalT { .. }
            | TypeInner::AnnotT(..)
            | TypeInner::TypeAppT(..)
            | TypeInner::ThisTypeAppT(..)
            | TypeInner::KeysT(..)
            | TypeInner::NamespaceT(_)
            | TypeInner::NominalT { .. }
            | TypeInner::DefT(_, deref!(DefTInner::EmptyT))
    )
}

/// Shared key extraction for concrete types used by both `flow_js::dispatch::get_keys`
/// and `annotation_inference` (`AnnotGetKeysT`).
pub fn concrete_keys_of_t<'cx, E>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    mut concretize: impl FnMut(&mut Context<'cx>, &Reason, &Type) -> Result<Vec<Type>, E>,
    reason_op: &Reason,
    t: &Type,
    include_symbols: bool,
) -> Result<ConcreteKeys, E> {
    match t.deref() {
        TypeInner::DefT(_, deref!(DefTInner::ObjT(obj))) => {
            let (prop_ids, dict_keys) =
                key_sources_of_obj_t(|reason, t| concretize(cx, reason, t), obj)?;
            let keylist = keylist_of_prop_ids(cx, env, &prop_ids, reason_op, include_symbols);
            Ok(ConcreteKeys::Sources { keylist, dict_keys })
        }
        TypeInner::DefT(_, deref!(DefTInner::InstanceT(instance_t))) => {
            let (prop_ids, dict_keys) = key_sources_of_instance_t(
                cx,
                |cx, reason, t| concretize(cx, reason, t),
                instance_t,
            )?;
            let keylist = keylist_of_prop_ids(cx, env, &prop_ids, reason_op, include_symbols);
            Ok(ConcreteKeys::Sources { keylist, dict_keys })
        }
        // keyof any -> any: any in any out.
        TypeInner::AnyT(_, _) => Ok(ConcreteKeys::Type(any_result(t, reason_op.dupe()))),
        TypeInner::PlaceholderT(_) => {
            if env.restrictive_placeholders() {
                if include_symbols {
                    Ok(ConcreteKeys::Type(empty_t::why(reason_op.dupe())))
                } else {
                    Ok(ConcreteKeys::Other)
                }
            } else {
                Ok(ConcreteKeys::Type(any_result(t, reason_op.dupe())))
            }
        }
        // Type-level `keyof` of `undefined`, `null`, and `unknown` is `empty`, matching TypeScript.
        _ if include_symbols && is_empty_type_level_keys(t) => {
            Ok(ConcreteKeys::Type(empty_t::why(reason_op.dupe())))
        }
        TypeInner::UnionT(_, rep) if include_symbols => {
            // Fast path when every member is already concrete (the common case in `dispatch::get_keys`,
            // where `concretize_kept_union` already flattened and concretized the union): zero allocations.
            let mut first_placeholder: Option<&Type> = None;
            let mut has_empty_keys = false;
            let mut needs_slow_path = false;
            let first = rep.members_iter().next();
            let mut all_same = true;
            for m in rep.members_iter() {
                if let Some(f) = first
                    && !Type::ptr_eq(m, f)
                {
                    all_same = false;
                }
                match m.deref() {
                    TypeInner::AnyT(_, _) => {
                        return Ok(ConcreteKeys::Type(any_result(m, reason_op.dupe())));
                    }
                    TypeInner::PlaceholderT(_) => {
                        if env.restrictive_placeholders() {
                            has_empty_keys = true;
                        } else {
                            first_placeholder.get_or_insert(m);
                        }
                    }
                    _ if is_empty_type_level_keys(m) => {
                        has_empty_keys = true;
                    }
                    _ if needs_union_member_resolution(m) => {
                        needs_slow_path = true;
                        break;
                    }
                    _ => {}
                }
            }
            if !needs_slow_path {
                if let Some(placeholder) = first_placeholder {
                    return Ok(ConcreteKeys::Type(any_result(
                        placeholder,
                        reason_op.dupe(),
                    )));
                }
                if has_empty_keys {
                    return Ok(ConcreteKeys::Type(empty_t::why(reason_op.dupe())));
                }
                if all_same && let Some(single) = first {
                    return match concrete_keys_of_t(
                        cx,
                        env,
                        concretize,
                        reason_op,
                        single,
                        include_symbols,
                    )? {
                        ConcreteKeys::Other => Ok(ConcreteKeys::Single(single.dupe())),
                        other => Ok(other),
                    };
                }
                return Ok(ConcreteKeys::Other);
            }

            // Slow path (e.g. `annotation_inference` with unconcretized aliases, `KeysT`,
            // `NamespaceT`, `NominalT`, or nested unions).
            let mut worklist: VecDeque<(Type, bool)> =
                rep.members_iter().map(|m| (m.dupe(), false)).collect();
            let mut seen_nominals: Vec<Type> = Vec::new();
            let mut members: Vec<Type> = Vec::new();
            let mut placeholder: Option<Type> = None;
            let mut has_empty = false;
            while let Some((m, already_concretized)) = worklist.pop_front() {
                match m.deref() {
                    TypeInner::AnyT(_, _) => {
                        return Ok(ConcreteKeys::Type(any_result(&m, reason_op.dupe())));
                    }
                    TypeInner::PlaceholderT(_) => {
                        if env.restrictive_placeholders() {
                            has_empty = true;
                        } else if placeholder.is_none() {
                            placeholder = Some(m);
                        }
                    }
                    TypeInner::DefT(_, deref!(DefTInner::EmptyT)) => {}
                    _ if is_empty_type_level_keys(&m) => {
                        has_empty = true;
                    }
                    TypeInner::UnionT(_, nested) => {
                        for nm in nested.members_iter() {
                            worklist.push_back((nm.dupe(), already_concretized));
                        }
                    }
                    TypeInner::NamespaceT(ns) => {
                        worklist.push_back((ns.values_type.dupe(), false));
                    }
                    TypeInner::NominalT { nominal_type, .. }
                        if !matches!(
                            nominal_type.nominal_id,
                            flow_typing_type::type_::nominal::Id::StuckEval(
                                flow_typing_type::type_::nominal::StuckEvalKind::StuckEvalForRunningEvaluation(_)
                            )
                        ) && !seen_nominals.iter().any(|s| Type::ptr_eq(s, &m))
                            && let Some(inner) =
                                visible_underlying_t(cx, nominal_type.as_ref()).or(nominal_type.upper_t.as_ref()) =>
                    {
                        seen_nominals.push(m.dupe());
                        worklist.push_back((inner.dupe(), false));
                    }
                    TypeInner::OpenT(_)
                    | TypeInner::EvalT { .. }
                    | TypeInner::AnnotT(..)
                    | TypeInner::TypeAppT(..)
                    | TypeInner::ThisTypeAppT(..)
                    | TypeInner::KeysT(..)
                        if !already_concretized =>
                    {
                        for cm in concretize(cx, reason_of_t(&m), &m)? {
                            worklist.push_back((cm, true));
                        }
                    }
                    _ => {
                        if !members.iter().any(|existing| Type::ptr_eq(existing, &m)) {
                            members.push(m);
                        }
                    }
                }
            }
            if let Some(placeholder) = placeholder {
                return Ok(ConcreteKeys::Type(any_result(
                    &placeholder,
                    reason_op.dupe(),
                )));
            }
            if has_empty || members.is_empty() {
                return Ok(ConcreteKeys::Type(empty_t::why(reason_op.dupe())));
            }
            if let [single] = members.as_slice() {
                return match concrete_keys_of_t(
                    cx,
                    env,
                    concretize,
                    reason_op,
                    single,
                    include_symbols,
                )? {
                    ConcreteKeys::Other => Ok(ConcreteKeys::Single(single.dupe())),
                    other => Ok(other),
                };
            }
            Ok(ConcreteKeys::Other)
        }
        _ => Ok(ConcreteKeys::Other),
    }
}

pub fn objt_to_obj_rest<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    props_tmap: flow_typing_type::type_::properties::Id,
    obj_kind: flow_typing_type::type_::ObjKind,
    reason_op: &Reason,
    reason_obj: &Reason,
    xs: &[flow_data_structure_wrapper::smol_str::FlowSmolStr],
    literal: bool,
    strictness_kind: TypeStrictnessKind,
) -> Result<Type, FlowJsException> {
    use flow_common::polarity::Polarity;
    use flow_common::reason::Name;
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_type::type_::FieldData;
    use flow_typing_type::type_::Property;
    use flow_typing_type::type_::PropertyInner;
    use flow_typing_type::type_::VirtualRootUseOp;
    use flow_typing_type::type_::VirtualUseOp;
    use flow_typing_type::type_util::reason_of_t;

    let mut props = cx.find_props(props_tmap);
    for x in xs {
        props.remove(&Name::new(x.dupe()));
    }
    let obj_name = match reason_obj.desc(true) {
        Some(VirtualReasonDesc::RType(name) | VirtualReasonDesc::RIdentifier(name)) => {
            Some(name.dupe())
        }
        _ => None,
    };
    let use_op: UseOp = VirtualUseOp::op(VirtualRootUseOp::ObjectRest(Box::new(ObjectRestData {
        op_loc: reason_op.loc().dupe(),
        obj_name,
    })));

    let props = {
        let mut new_props = BTreeMap::new();
        for (name, p) in props.iter() {
            let new_prop = match p.deref() {
                PropertyInner::Field(fd) => {
                    if !Polarity::compat(fd.polarity, Polarity::Positive) {
                        add_output_with_env(
                            cx,
                            env,
                            ErrorMessage::EPropNotReadable(Box::new(EPropNotReadableData {
                                prop_loc: reason_of_t(&fd.type_).loc().dupe(),
                                prop_name: Some(name.dupe()),
                                use_op: use_op.dupe(),
                            })),
                        )?;
                    }
                    Property::new(PropertyInner::Field(FieldData {
                        extra_locs: fd.preferred_def_locs_extra(),
                        key_loc: fd.key_loc.dupe(),
                        type_: fd.type_.dupe(),
                        polarity: Polarity::Neutral,
                        optional: fd.optional,
                    }))
                }
                PropertyInner::Set { key_loc: _, type_ } => {
                    add_output_with_env(
                        cx,
                        env,
                        ErrorMessage::EPropNotReadable(Box::new(EPropNotReadableData {
                            prop_loc: reason_of_t(type_).loc().dupe(),
                            prop_name: Some(name.dupe()),
                            use_op: use_op.dupe(),
                        })),
                    )?;
                    p.dupe()
                }
                _ => p.dupe(),
            };
            new_props.insert(name.dupe(), new_prop);
        }
        flow_typing_type::type_::properties::PropertiesMap::from(new_props)
    };

    let proto = Type::new(TypeInner::ObjProtoT(reason_op.dupe()));
    Ok(crate::obj_type::mk_with_proto_and_strictness(
        cx,
        reason_op.dupe(),
        obj_kind,
        None,
        Some(props),
        None,
        proto,
        strictness_kind,
        ObjLiteral::of_literal(literal),
    ))
}

// $Values

pub fn get_values_type_of_obj_t<'cx>(
    cx: &mut Context<'cx>,
    o: &flow_typing_type::type_::ObjType,
    reason: Reason,
) -> Type {
    use flow_typing_type::type_::property;
    use flow_typing_type::type_util::union_of_ts;
    use flow_typing_visitors::type_mapper::union_flatten;

    let flags = &o.flags;
    let tmap = o.props_tmap.dupe();
    // Find all of the props.
    let props = cx.find_props(tmap);

    // Get the read type for all readable properties and discard the rest.
    let mut ts: Vec<Type> = Vec::new();
    for (_, prop) in props.iter() {
        if let Some(t) = property::read_t(prop) {
            ts.push(t);
        }
    }
    // If the object has dictionary values then add them to our types.
    for dict in crate::obj_type::get_dicts(&flags.obj_kind) {
        ts.push(dict.value.dupe());
    }
    // Create a union type from all our selected types.
    let ts = union_flatten(cx, ts);
    union_of_ts(reason, ts, None)
}

pub fn get_values_type_of_instance_t<'cx>(
    cx: &mut Context<'cx>,
    own_props: flow_typing_type::type_::properties::Id,
    dicts: &[flow_typing_type::type_::DictType],
    reason: Reason,
) -> Type {
    use flow_common::polarity::Polarity;
    use flow_typing_type::type_::property;
    use flow_typing_type::type_util::union_of_ts;
    use flow_typing_visitors::type_mapper::union_flatten;

    // Find all of the props.
    let props = cx.find_props(own_props);
    // Get the read type for all readable properties and discard the rest.
    let mut ts: Vec<Type> = Vec::new();
    for (_, prop) in props.iter() {
        if let Some(t) = property::read_t(prop) {
            ts.push(t);
        }
    }
    for d in dicts {
        if Polarity::compat(d.dict_polarity, Polarity::Positive) {
            ts.push(d.value.dupe());
        }
    }
    // Create a union type from all our selected types.
    let ts = union_flatten(cx, ts);
    union_of_ts(reason, ts, None)
}

/// The result of an operation on `l`, which is `any` or a placeholder: a placeholder for a
/// placeholder, and `any` of the same source otherwise.
pub fn any_result(l: &Type, reason: Reason) -> Type {
    use flow_typing_type::type_::any_t;
    use flow_typing_type::type_::mixed_t;
    use flow_typing_type::type_::placeholder_t;
    match l.deref() {
        TypeInner::AnyT(_, src) => any_t::why(*src, reason),
        TypeInner::PlaceholderT(data) => {
            placeholder_t::like(data, reason.dupe(), mixed_t::why(reason))
        }
        _ => placeholder_t::why(reason.dupe(), mixed_t::why(reason)),
    }
}

/// Like `any_result`, but the result of an operation on `any` is untyped `any`.
pub fn untyped_any_result(l: &Type, reason: Reason) -> Type {
    use flow_typing_type::type_::any_t;
    use flow_typing_type::type_::mixed_t;
    use flow_typing_type::type_::placeholder_t;
    match l.deref() {
        TypeInner::PlaceholderT(data) => {
            placeholder_t::like(data, reason.dupe(), mixed_t::why(reason))
        }
        _ => any_t::untyped(reason),
    }
}

pub fn unary_negate_lit(
    annot_loc: ALoc,
    reason: Reason,
    value_raw: (f64, FlowSmolStr),
) -> (Reason, (f64, FlowSmolStr)) {
    let reason = flow_common::reason::mk_reason(reason.desc(false).cloned(), annot_loc);
    let (value, raw) = flow_parser::ast_utils::negate_number_literal(value_raw);
    (reason, (value, raw))
}

pub fn unary_negate_bigint_lit(
    annot_loc: ALoc,
    reason: Reason,
    value_raw: (Option<i64>, FlowSmolStr),
) -> (Reason, (Option<i64>, FlowSmolStr)) {
    let reason = flow_common::reason::mk_reason(reason.desc(false).cloned(), annot_loc);
    let (value, raw) = flow_parser::ast_utils::negate_bigint_literal(value_raw);
    (reason, (value, raw))
}

fn arithmetic_operand_data(loc: ALoc, t: &Type) -> EArithmeticOperandData<ALoc> {
    let operand = type_reference_at_loc_for_error(t, loc.dupe());
    EArithmeticOperandData { loc, operand }
}

fn arithmetic_type_reference_for_error(loc: ALoc, t: &Type) -> ErrorTypeReferenceData<ALoc> {
    let type_desc = if matches!(
        t.deref(),
        TypeInner::DefT(_, def_t)
            if matches!(
                def_t.deref(),
                DefTInner::NullT(flow_typing_type::type_::NullSource::Maybe)
                    | DefTInner::VoidT(flow_typing_type::type_::VoidSource::Maybe)
            )
    ) {
        TypeOrTypeDescT::TypeDesc(ErrorTypeDesc::NullOrVoid)
    } else {
        type_or_type_desc_for_error(t)
    };
    ErrorTypeReferenceData {
        loc,
        reference_loc: type_util::loc_of_t(t).dupe(),
        type_desc,
    }
}

fn arithmetic_operand_error(loc: ALoc, t: &Type) -> ErrorMessage<ALoc> {
    ErrorMessage::EArithmeticOperand(Box::new(arithmetic_operand_data(loc, t)))
}

pub fn flow_unary_arith<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    operand_loc: ALoc,
    l: &Type,
    reason: Reason,
    kind: UnaryArithKind,
) -> Result<Type, FlowJsException> {
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::UnaryArithKind::*;
    use flow_typing_type::type_::any_t;
    use flow_typing_type::type_::bigint_module_t;
    use flow_typing_type::type_::num_module_t;

    match (kind, l.deref()) {
        (Minus, TypeInner::DefT(lreason, def_t)) => match def_t.deref() {
            DefTInner::SingletonNumT { from_annot, value } => {
                let annot_loc = reason.loc().dupe();
                let (new_reason, (new_val, new_raw)) =
                    unary_negate_lit(annot_loc, lreason.dupe(), (value.0, value.1.dupe()));
                Ok(Type::new(TypeInner::DefT(
                    new_reason,
                    DefT::new(DefTInner::SingletonNumT {
                        from_annot: *from_annot,
                        value: flow_typing_type::type_::NumberLiteral(new_val, new_raw),
                    }),
                )))
            }
            DefTInner::NumGeneralT { .. } => Ok(l.dupe()),
            DefTInner::SingletonBigIntT { from_annot, value } => {
                let annot_loc = reason.loc().dupe();
                let (new_reason, (new_val, new_raw)) =
                    unary_negate_bigint_lit(annot_loc, lreason.dupe(), (value.0, value.1.dupe()));
                Ok(Type::new(TypeInner::DefT(
                    new_reason,
                    DefT::new(DefTInner::SingletonBigIntT {
                        from_annot: *from_annot,
                        value: flow_typing_type::type_::BigIntLiteral(new_val, new_raw),
                    }),
                )))
            }
            DefTInner::BigIntGeneralT { .. } => Ok(l.dupe()),
            _ => {
                add_output_with_env(cx, env, arithmetic_operand_error(operand_loc, l))?;
                Ok(any_t::error(reason))
            }
        },
        (Plus, TypeInner::DefT(_, def_t))
            if matches!(def_t.deref(), DefTInner::BigIntGeneralT { .. }) =>
        {
            add_output_with_env(
                cx,
                env,
                ErrorMessage::EBigIntNumCoerce(Box::new(type_reference_at_loc_for_error(
                    l,
                    operand_loc,
                ))),
            )?;
            Ok(any_t::error(reason))
        }
        (Plus, _) => Ok(num_module_t::why(reason)),
        (BitNot, TypeInner::DefT(_, def_t))
            if matches!(
                def_t.deref(),
                DefTInner::NumGeneralT { .. } | DefTInner::SingletonNumT { .. }
            ) =>
        {
            Ok(num_module_t::why(reason))
        }
        (BitNot, TypeInner::DefT(_, def_t))
            if matches!(
                def_t.deref(),
                DefTInner::BigIntGeneralT { .. } | DefTInner::SingletonBigIntT { .. }
            ) =>
        {
            Ok(bigint_module_t::why(reason))
        }
        (Update, TypeInner::DefT(_, def_t))
            if matches!(
                def_t.deref(),
                DefTInner::NumGeneralT { .. } | DefTInner::SingletonNumT { .. }
            ) =>
        {
            Ok(num_module_t::why(reason))
        }
        (Update, TypeInner::DefT(_, def_t))
            if matches!(
                def_t.deref(),
                DefTInner::BigIntGeneralT { .. } | DefTInner::SingletonBigIntT { .. }
            ) =>
        {
            Ok(bigint_module_t::why(reason))
        }
        (_, TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_)) => {
            Ok(untyped_any_result(l, reason))
        }
        (_, _) => {
            add_output_with_env(cx, env, arithmetic_operand_error(operand_loc, l))?;
            Ok(any_t::error(reason))
        }
    }
}

pub fn flow_arith<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason: Reason,
    lhs_loc: ALoc,
    rhs_loc: ALoc,
    l: &Type,
    r: &Type,
    kind: ArithKind,
) -> Result<Type, FlowJsException> {
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::any_t;
    use flow_typing_type::type_::arith_kind::ArithKindInner;
    use flow_typing_type::type_::bigint_module_t;
    use flow_typing_type::type_::empty_t;
    use flow_typing_type::type_::num_module_t;
    use flow_typing_type::type_::str_module_t;

    let op = kind.1;

    match (l.deref(), r.deref()) {
        (TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_), _) => Ok(any_result(l, reason)),
        (_, TypeInner::AnyT(_, _) | TypeInner::PlaceholderT(_)) => Ok(any_result(r, reason)),
        // empty <> _ , _ <> empty
        (TypeInner::DefT(_, def_t), _) if matches!(def_t.deref(), DefTInner::EmptyT) => {
            Ok(empty_t::why(reason))
        }
        (_, TypeInner::DefT(_, def_t)) if matches!(def_t.deref(), DefTInner::EmptyT) => {
            Ok(empty_t::why(reason))
        }
        // num <> num
        (TypeInner::DefT(_, l_def), TypeInner::DefT(_, r_def))
            if matches!(
                l_def.deref(),
                DefTInner::NumGeneralT { .. } | DefTInner::SingletonNumT { .. }
            ) && matches!(
                r_def.deref(),
                DefTInner::NumGeneralT { .. } | DefTInner::SingletonNumT { .. }
            ) =>
        {
            Ok(num_module_t::why(reason))
        }
        (TypeInner::DefT(_, def_t), _)
            if op == ArithKindInner::RShift3
                && matches!(
                    def_t.deref(),
                    DefTInner::BigIntGeneralT { .. } | DefTInner::SingletonBigIntT { .. }
                ) =>
        {
            add_output_with_env(
                cx,
                env,
                ErrorMessage::EBigIntRShift3(Box::new(type_reference_at_loc_for_error(l, lhs_loc))),
            )?;
            Ok(any_t::error(reason))
        }
        (TypeInner::DefT(_, l_def), TypeInner::DefT(_, r_def))
            if matches!(
                l_def.deref(),
                DefTInner::BigIntGeneralT { .. } | DefTInner::SingletonBigIntT { .. }
            ) && matches!(
                r_def.deref(),
                DefTInner::BigIntGeneralT { .. } | DefTInner::SingletonBigIntT { .. }
            ) =>
        {
            Ok(bigint_module_t::why(reason))
        }
        (TypeInner::DefT(_, l_def), TypeInner::DefT(_, r_def))
            if op == ArithKindInner::Plus
                && ((matches!(
                    l_def.deref(),
                    DefTInner::StrGeneralT { .. } | DefTInner::SingletonStrT { .. }
                ) && matches!(
                    r_def.deref(),
                    DefTInner::StrGeneralT { .. } | DefTInner::SingletonStrT { .. }
                )) || (matches!(
                    l_def.deref(),
                    DefTInner::StrGeneralT { .. } | DefTInner::SingletonStrT { .. }
                ) && matches!(
                    r_def.deref(),
                    DefTInner::NumGeneralT { .. } | DefTInner::SingletonNumT { .. }
                )) || (matches!(
                    l_def.deref(),
                    DefTInner::NumGeneralT { .. } | DefTInner::SingletonNumT { .. }
                ) && matches!(
                    r_def.deref(),
                    DefTInner::StrGeneralT { .. } | DefTInner::SingletonStrT { .. }
                ))) =>
        {
            Ok(str_module_t::why(reason))
        }
        (TypeInner::TemplateLiteralT { .. }, TypeInner::TemplateLiteralT { .. })
            if op == ArithKindInner::Plus =>
        {
            Ok(str_module_t::why(reason))
        }
        (TypeInner::TemplateLiteralT { .. }, TypeInner::DefT(_, r_def))
            if op == ArithKindInner::Plus
                && matches!(
                    r_def.deref(),
                    DefTInner::StrGeneralT { .. }
                        | DefTInner::SingletonStrT { .. }
                        | DefTInner::NumGeneralT { .. }
                        | DefTInner::SingletonNumT { .. }
                ) =>
        {
            Ok(str_module_t::why(reason))
        }
        (TypeInner::DefT(_, l_def), TypeInner::TemplateLiteralT { .. })
            if op == ArithKindInner::Plus
                && matches!(
                    l_def.deref(),
                    DefTInner::StrGeneralT { .. }
                        | DefTInner::SingletonStrT { .. }
                        | DefTInner::NumGeneralT { .. }
                        | DefTInner::SingletonNumT { .. }
                ) =>
        {
            Ok(str_module_t::why(reason))
        }
        _ => {
            add_output_with_env(
                cx,
                env,
                ErrorMessage::EInvalidBinaryArith(Box::new(EInvalidBinaryArithData {
                    loc: reason.loc().dupe(),
                    left: arithmetic_type_reference_for_error(lhs_loc, l),
                    right: arithmetic_type_reference_for_error(rhs_loc, r),
                    kind,
                })),
            )?;
            Ok(any_t::error(reason))
        }
    }
}

/// Whether two instance types are instances of the same class or interface, which subtyping then
/// relates by their type arguments. An inline interface is structural: it is the same class as no
/// other instance, not even another instance of it whose members were substituted, but it is the
/// same type as itself.
pub fn is_same_instance_type(
    i1: &flow_typing_type::type_::InstanceT,
    i2: &flow_typing_type::type_::InstanceT,
) -> bool {
    i1.ptr_eq(i2)
        || i1.inst.class_id == i2.inst.class_id
            && i1.inst.class_id != flow_aloc::ALocId::none()
            && !matches!(
                i1.inst.inst_kind,
                InstanceKind::InterfaceKind { inline: true, .. }
            )
}

/// Whether two annotations resolve to the same instance type without type arguments. Each
/// annotation site of an interface gets its own `this`-specialized copy of the instance, so
/// this compares nominally, as `InstanceT ~> InstanceT` does.
pub fn is_same_non_generic_instance_annot(cx: &mut Context<'_>, t1: &Type, t2: &Type) -> bool {
    let t1 = cx.find_resolved(t1);
    let t2 = cx.find_resolved(t2);
    match (t1.deref(), t2.deref()) {
        (TypeInner::DefT(_, d1), TypeInner::DefT(_, d2)) => match (d1.deref(), d2.deref()) {
            (DefTInner::InstanceT(i1), DefTInner::InstanceT(i2)) => {
                is_same_instance_type(i1, i2)
                    && i1.inst.type_args.is_empty()
                    && i2.inst.type_args.is_empty()
            }
            _ => false,
        },
        _ => false,
    }
}

// TypeAppT ~> TypeAppT has special behavior that flows the type arguments directly
// instead of evaluating the types and then flowing the results to each other. This is
// a bug that should be removed because it breaks transitivity, which can cause errors
// on code like:
// type ReadOnly<O> = {+[key in keyof O]: O[key]};
// type O1 = {foo: number};
// type O2 = {foo: string | number};
// declare const x: ReadOnly<O1>;
// (x: ReadOnly<O2>); // ERROR
//
// In order to prevent this in common mapped type and other cases, we do a best-effort
// check to see if the RHS contains a mapped type, other utility type, or a template
// literal type (whose subtyping is not captured by parameter variance). This traversal
// is extremely limited and does not attempt to be exhaustive.
pub fn wraps_utility_type<'cx>(cx: &mut Context<'cx>, tin: &Type) -> bool {
    use std::collections::BTreeSet;

    let mut seen_open_id: BTreeSet<i32> = BTreeSet::new();
    let mut seen_eval_id: BTreeSet<flow_typing_type::type_::eval::Id> = BTreeSet::new();

    fn loop_inner<'cx>(
        cx: &mut Context<'cx>,
        t: &Type,
        seen_open_id: &mut BTreeSet<i32>,
        seen_eval_id: &mut BTreeSet<flow_typing_type::type_::eval::Id>,
    ) -> bool {
        use flow_typing_type::type_::DefTInner;
        use flow_typing_type::type_::Destructor;
        use flow_typing_type::type_::DestructorConditionalTypeData;
        use flow_typing_type::type_::PolyTData;

        match t.deref() {
            TypeInner::EvalT {
                type_,
                defer_use_t,
                id: _,
            } if matches!(type_.deref(), TypeInner::GenericT(..))
                && matches!(defer_use_t.2.deref(), Destructor::ReadOnlyType) =>
            {
                // Handles special cases targeting tests/typeapp_opt/stylex.js
                true
            }
            TypeInner::EvalT {
                type_: _,
                defer_use_t,
                id: _,
            } if matches!(
                defer_use_t.2.deref(),
                Destructor::ConditionalType(deref!(DestructorConditionalTypeData { true_t, .. })) if matches!(true_t.deref(), TypeInner::GenericT(..))
            ) =>
            {
                true
            }
            TypeInner::EvalT {
                type_: _,
                defer_use_t,
                id: _,
            } if matches!(
                defer_use_t.2.deref(),
                Destructor::ConditionalType(deref!(DestructorConditionalTypeData { false_t, .. })) if matches!(false_t.deref(), TypeInner::GenericT(..))
            ) =>
            {
                true
            }
            TypeInner::EvalT {
                type_: inner_t,
                defer_use_t,
                id,
            } if matches!(defer_use_t.2.deref(), Destructor::ReadOnlyType) => {
                if seen_eval_id.contains(id) {
                    false
                } else {
                    seen_eval_id.insert(id.dupe());
                    loop_inner(cx, inner_t, seen_open_id, seen_eval_id)
                }
            }
            TypeInner::EvalT {
                type_: _,
                defer_use_t,
                id: _,
            } if matches!(
                defer_use_t.2.deref(),
                Destructor::MappedType(deref!(
                    flow_typing_type::type_::DestructorMappedTypeData { .. }
                ))
            ) =>
            {
                true
            }
            // Transparent type aliases whose body is a template literal type cannot
            // be checked by parameter-variance comparison alone: template literal
            // subtyping admits relationships (e.g. prefix extension) that aren't
            // captured by pointwise covariance/contravariance of the type arguments.
            // Treat these like other utility types — skip the TypeAppT-vs-TypeAppT
            // fast path and force expansion of both sides so the template-literal
            // subtyping rules in subtyping_kit can run.
            TypeInner::TemplateLiteralT { .. } => true,
            TypeInner::DefT(_, def_t) => match def_t.deref() {
                DefTInner::TypeT(_, inner_t) => loop_inner(cx, inner_t, seen_open_id, seen_eval_id),
                DefTInner::PolyT(deref!(PolyTData { t_out, .. })) => {
                    loop_inner(cx, t_out, seen_open_id, seen_eval_id)
                }
                _ => false,
            },
            TypeInner::OpenT(tvar) => {
                let id = tvar.id() as i32;
                if seen_open_id.contains(&id) {
                    false
                } else {
                    seen_open_id.insert(id);
                    let resolved = cx.resolve_tvar(id);
                    loop_inner(cx, &resolved, seen_open_id, seen_eval_id)
                }
            }
            TypeInner::TypeAppT(
                deref!(TypeAppTData {
                    reason: _,
                    use_op: _,
                    type_,
                    targs: _,
                    from_value: _,
                    use_desc: _,
                    strictness_kind: _,
                }),
            ) => loop_inner(cx, type_, seen_open_id, seen_eval_id),
            _ => false,
        }
    }

    loop_inner(cx, tin, &mut seen_open_id, &mut seen_eval_id)
}

// Tuples

pub fn validate_tuple_elements<'cx>(
    cx: &mut Context<'cx>,
    env: &FlowJsEnv,
    reason_tuple: &Reason,
    error_on_req_after_opt: bool,
    elements: &[flow_typing_type::type_::TupleElement],
) -> Result<(bool, (usize, usize)), FlowJsException> {
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_type::type_::TupleElement;

    let mut valid = true;
    let mut prev_element: Option<&TupleElement> = None;

    for element in elements {
        let optional = element.optional;
        let reason_element = &element.reason;

        if optional {
            prev_element = Some(element);
        } else {
            valid = match prev_element {
                Some(TupleElement {
                    name: optional_name,
                    optional: true,
                    reason: reason_optional,
                    ..
                }) if valid => {
                    if error_on_req_after_opt {
                        add_output_with_env(
                            cx,
                            env,
                            ErrorMessage::ETupleRequiredAfterOptional(Box::new(
                                ETupleRequiredAfterOptionalData {
                                    tuple_loc: reason_tuple.loc().dupe(),
                                    required: TupleElementReferenceData {
                                        loc: reason_element.loc().dupe(),
                                        name: element.name.dupe(),
                                    },
                                    optional: TupleElementReferenceData {
                                        loc: reason_optional.loc().dupe(),
                                        name: optional_name.dupe(),
                                    },
                                },
                            )),
                        )?;
                    }
                    false
                }
                _ => valid,
            };
            prev_element = Some(element);
        }
    }

    let arity = tuple_arity(elements);
    Ok((valid, arity))
}

/// The arity of a tuple type with `elements`: its number of required elements, and of all its
/// elements.
pub fn tuple_arity(elements: &[flow_typing_type::type_::TupleElement]) -> (usize, usize) {
    let num_req = elements.iter().filter(|element| !element.optional).count();
    (num_req, elements.len())
}

pub fn mk_tuple_type<'cx, F>(
    cx: &mut Context<'cx>,
    strictness_kind: TypeStrictnessKind,
    id: flow_typing_type::type_::eval::Id,
    mk_type_destructor: F,
    inexact: bool,
    reason: Reason,
    elements: Vec<flow_typing_type::type_::UnresolvedParam>,
) -> Result<Type, FlowJsException>
where
    F: FnOnce(
        &mut Context<'cx>,
        UseOp,
        Reason,
        Type,
        flow_typing_type::type_::Destructor,
        flow_typing_type::type_::eval::Id,
    ) -> Result<Type, FlowJsException>,
{
    use flow_typing_type::type_::ArrType;
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::Destructor;
    use flow_typing_type::type_::DestructorSpreadTupleTypeData;
    use flow_typing_type::type_::ResolvedArgData;
    use flow_typing_type::type_::ResolvedParam;
    use flow_typing_type::type_::TupleATData;
    use flow_typing_type::type_::TupleElement;
    use flow_typing_type::type_::UnresolvedArgData;
    use flow_typing_type::type_::UnresolvedParam;
    use flow_typing_type::type_::any_t;
    use flow_typing_type::type_::mixed_t;
    use flow_typing_type::type_util::reason_of_t;
    use flow_typing_type::type_util::tuple_ts_of_elements;
    use flow_typing_type::type_util::union_of_ts;

    let env = &FlowJsEnv::entry();
    let mut resolved_rev: flow_data_structure_wrapper::list::FlowOcamlList<(
        TupleElement,
        Option<flow_typing_generics::GenericId>,
    )> = flow_data_structure_wrapper::list::FlowOcamlList::new();
    let mut unresolved_rev: flow_data_structure_wrapper::list::FlowOcamlList<UnresolvedParam> =
        flow_data_structure_wrapper::list::FlowOcamlList::new();
    let mut first_spread: Option<(Reason, Option<ALoc>, Type)> = None;

    for el in elements {
        match (&el, &first_spread) {
            (
                UnresolvedParam::UnresolvedArg(deref!(UnresolvedArgData(tuple_el, generic))),
                None,
            ) => {
                resolved_rev.push_front((tuple_el.clone(), generic.clone()));
            }
            (UnresolvedParam::UnresolvedSpreadArg(spread), None) => {
                first_spread = Some((
                    reason_of_t(&spread.0).dupe(),
                    spread.1.dupe(),
                    spread.0.dupe(),
                ));
            }
            (_, Some(_)) => {
                unresolved_rev.push_front(el);
            }
        }
    }

    match first_spread {
        Some((reason_spread, spread_loc, spread_t)) => {
            let mut unresolved = unresolved_rev;
            unresolved.reverse();
            let resolved_rev: flow_data_structure_wrapper::list::FlowOcamlList<ResolvedParam> =
                resolved_rev
                    .iter()
                    .map(|(el, generic)| {
                        ResolvedParam::ResolvedArg(Box::new(ResolvedArgData(
                            el.clone(),
                            generic.clone(),
                        )))
                    })
                    .collect();

            mk_type_destructor(
                cx,
                unknown_use(),
                reason.dupe(),
                spread_t,
                Destructor::SpreadTupleType(Box::new(DestructorSpreadTupleTypeData {
                    reason_tuple: reason,
                    reason_spread,
                    spread_loc,
                    inexact,
                    resolved: resolved_rev,
                    unresolved,
                    strictness_kind,
                })),
                id,
            )
        }
        None => {
            let elements: Vec<TupleElement> = {
                let mut r = resolved_rev;
                r.reverse();
                r.iter().map(|(el, _)| el.clone()).collect()
            };
            let (valid, arity) = validate_tuple_elements(cx, env, &reason, true, &elements)?;
            let arity = (arity.0 as i32, arity.1 as i32);

            if valid {
                let elem_t = if inexact {
                    let reason_mixed = reason.dupe().replace_desc(None);
                    mixed_t::make_with_source(
                        reason_mixed,
                        flow_typing_type::type_::MixedSource::TupleUnknownElementFromInexact,
                    )
                } else {
                    let ts = tuple_ts_of_elements(&elements);
                    let elem_t_reason = reason.dupe().replace_desc(None);
                    union_of_ts(elem_t_reason, ts, None)
                };
                Ok(Type::new(TypeInner::DefT(
                    reason,
                    DefT::new(DefTInner::ArrT(std::rc::Rc::new(ArrType::TupleAT(
                        Box::new(TupleATData {
                            elem_t,
                            elements: elements.into(),
                            arity,
                            inexact,
                            rest: None,
                            react_dro: None,
                            strictness_kind,
                            literal: ArrLiteral::NonLiteral,
                            fresh: false,
                        }),
                    )))),
                )))
            } else {
                Ok(any_t::error(reason))
            }
        }
    }
}

pub mod render_types {
    use std::ops::Deref;
    use std::rc::Rc;

    use dupe::Dupe;
    use flow_aloc::ALoc;
    use flow_common::reason::Reason;
    use flow_common::reason::VirtualReasonDesc;
    use flow_common::reason::mk_reason;
    use flow_data_structure_wrapper::ord_map::FlowOrdMap;
    use flow_typing_context::Context;
    use flow_typing_errors::error_message::EInvalidRendersTypeArgumentData;
    use flow_typing_errors::error_message::ErrorMessage;
    use flow_typing_errors::intermediate_error_types::InvalidRenderTypeKind;
    use flow_typing_type::type_::CanonicalRendersForm;
    use flow_typing_type::type_::ComponentKind;
    use flow_typing_type::type_::DefT;
    use flow_typing_type::type_::DefTInner;
    use flow_typing_type::type_::GenericTData;
    use flow_typing_type::type_::PolyTData;
    use flow_typing_type::type_::ReactAbstractComponentTData;
    use flow_typing_type::type_::RendersVariant;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_::TypeInner;
    use flow_typing_type::type_::any_t;
    use flow_typing_type::type_::type_collector::TypeCollector;
    use flow_typing_type::type_util::union_of_ts;
    use flow_utils_concurrency::job_error::JobError;
    use vec1::Vec1;

    use crate::flow_js_utils::add_output_non_speculating;
    use crate::flow_js_utils::builtin_react_renders_exactly_nominal_id;
    use crate::flow_js_utils::type_reference_for_error;
    use crate::type_subst;
    use crate::type_subst::Purpose;

    fn allow_child_renders(
        parent_variant: &RendersVariant,
        child_variant: &RendersVariant,
    ) -> bool {
        match (parent_variant, child_variant) {
            (RendersVariant::RendersNormal, RendersVariant::RendersNormal) => true,
            (
                RendersVariant::RendersNormal,
                RendersVariant::RendersMaybe | RendersVariant::RendersStar,
            ) => false,
            (
                RendersVariant::RendersMaybe,
                RendersVariant::RendersNormal | RendersVariant::RendersMaybe,
            ) => true,
            (RendersVariant::RendersMaybe, RendersVariant::RendersStar) => false,
            (RendersVariant::RendersStar, _) => true,
        }
    }

    fn ast_render_variant_of_render_variant(
        variant: &RendersVariant,
    ) -> flow_parser::ast::types::RendersVariant {
        match variant {
            RendersVariant::RendersNormal => flow_parser::ast::types::RendersVariant::Normal,
            RendersVariant::RendersMaybe => flow_parser::ast::types::RendersVariant::Maybe,
            RendersVariant::RendersStar => flow_parser::ast::types::RendersVariant::Star,
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum PotentialFixableErrorKind {
        InvalidRendersNullVoidFalse,
        InvalidRendersIterable,
    }

    struct ErrorAcc {
        potential_fixable_error_acc: Option<(Vec1<Type>, PotentialFixableErrorKind)>,
        normal_errors: Vec<ErrorMessage<ALoc>>,
    }

    struct RenderTypeNormalizationContext<'a, 'cx, F, G>
    where
        F: Fn(&mut Context<'cx>, &Type) -> Result<Vec<Type>, JobError>,
        G: Fn(&mut Context<'cx>, &Type) -> Result<bool, JobError>,
    {
        cx: &'a mut Context<'cx>,
        type_collector: TypeCollector,
        error_acc: ErrorAcc,
        arg_loc: ALoc,
        result_reason: Reason,
        renders_variant: RendersVariant,
        concretize: F,
        is_iterable_for_better_error: G,
    }

    fn merge_error_acc_with_potential_fixable_error<'cx, F, G>(
        normalization_cx: &mut RenderTypeNormalizationContext<'_, 'cx, F, G>,
        new_error: (Type, PotentialFixableErrorKind),
    ) where
        F: Fn(&mut Context<'cx>, &Type) -> Result<Vec<Type>, JobError>,
        G: Fn(&mut Context<'cx>, &Type) -> Result<bool, JobError>,
    {
        let error_acc = &mut normalization_cx.error_acc;
        let (r, k2) = new_error;
        error_acc.potential_fixable_error_acc = match error_acc.potential_fixable_error_acc.take() {
            None => Some((Vec1::new(r), k2)),
            Some((mut rs, k1)) => {
                let k = match (k1, k2) {
                    (
                        PotentialFixableErrorKind::InvalidRendersNullVoidFalse,
                        PotentialFixableErrorKind::InvalidRendersNullVoidFalse,
                    ) => PotentialFixableErrorKind::InvalidRendersNullVoidFalse,
                    _ => PotentialFixableErrorKind::InvalidRendersIterable,
                };
                rs.push(r);
                Some((rs, k))
            }
        };
    }

    fn merge_error_acc_with_normal_error<'cx, F, G>(
        normalization_cx: &mut RenderTypeNormalizationContext<'_, 'cx, F, G>,
        e: ErrorMessage<ALoc>,
    ) where
        F: Fn(&mut Context<'cx>, &Type) -> Result<Vec<Type>, JobError>,
        G: Fn(&mut Context<'cx>, &Type) -> Result<bool, JobError>,
    {
        let error_acc = &mut normalization_cx.error_acc;
        error_acc.normal_errors.push(e);
    }

    fn on_concretized_renders_normalization<'cx, F, G>(
        normalization_cx: &mut RenderTypeNormalizationContext<'_, 'cx, F, G>,
        resolved_elem: &Type,
        t: Type,
    ) -> Result<(), JobError>
    where
        F: Fn(&mut Context<'cx>, &Type) -> Result<Vec<Type>, JobError>,
        G: Fn(&mut Context<'cx>, &Type) -> Result<bool, JobError>,
    {
        match t.deref() {
            TypeInner::DefT(_, def_t) => match def_t.deref() {
                DefTInner::RendersT(renders_form, _) => match renders_form.deref() {
                    CanonicalRendersForm::NominalRenders { .. } => {
                        normalization_cx.type_collector.add(t.dupe());
                        return Ok(());
                    }
                    CanonicalRendersForm::StructuralRenders {
                        renders_variant: child_variant,
                        renders_structural_type,
                    } => {
                        if allow_child_renders(&normalization_cx.renders_variant, child_variant) {
                            for concretized in (normalization_cx.concretize)(
                                normalization_cx.cx,
                                renders_structural_type,
                            )? {
                                on_concretized_renders_normalization(
                                    normalization_cx,
                                    resolved_elem,
                                    concretized,
                                )?;
                            }
                        } else {
                            normalization_cx
                                .type_collector
                                .add(any_t::error(normalization_cx.result_reason.dupe()));
                            merge_error_acc_with_normal_error(
                                normalization_cx,
                                ErrorMessage::EInvalidRendersTypeArgument(Box::new(
                                    EInvalidRendersTypeArgumentData {
                                        loc: normalization_cx.arg_loc.dupe(),
                                        renders_variant: ast_render_variant_of_render_variant(
                                            &normalization_cx.renders_variant,
                                        ),
                                        invalid_render_type_kind:
                                            InvalidRenderTypeKind::UncategorizedInvalidRenders,
                                        invalid_types: Vec1::new(type_reference_for_error(&t)),
                                    },
                                )),
                            );
                        }
                        return Ok(());
                    }
                    CanonicalRendersForm::DefaultRenders => {
                        normalization_cx
                            .type_collector
                            .add(any_t::error(normalization_cx.result_reason.dupe()));
                        merge_error_acc_with_normal_error(
                            normalization_cx,
                            ErrorMessage::EInvalidRendersTypeArgument(Box::new(
                                EInvalidRendersTypeArgumentData {
                                    loc: normalization_cx.arg_loc.dupe(),
                                    renders_variant: ast_render_variant_of_render_variant(
                                        &normalization_cx.renders_variant,
                                    ),
                                    invalid_render_type_kind:
                                        InvalidRenderTypeKind::UncategorizedInvalidRenders,
                                    invalid_types: Vec1::new(type_reference_for_error(&t)),
                                },
                            )),
                        );
                        return Ok(());
                    }
                    _ => {}
                },
                _ => {}
            },
            _ => {}
        }
        normalization_cx
            .type_collector
            .add(any_t::error(normalization_cx.result_reason.dupe()));
        merge_error_acc_with_normal_error(
            normalization_cx,
            ErrorMessage::EInvalidRendersTypeArgument(Box::new(EInvalidRendersTypeArgumentData {
                loc: normalization_cx.arg_loc.dupe(),
                renders_variant: ast_render_variant_of_render_variant(
                    &normalization_cx.renders_variant,
                ),
                invalid_render_type_kind: InvalidRenderTypeKind::InvalidRendersStructural(
                    type_reference_for_error(&t),
                ),
                invalid_types: Vec1::new(type_reference_for_error(resolved_elem)),
            })),
        );
        Ok(())
    }

    fn on_concretized_component_normalization<'cx, F, G>(
        normalization_cx: &mut RenderTypeNormalizationContext<'_, 'cx, F, G>,
        resolved_elem: &Type,
        t: Type,
    ) -> Result<(), JobError>
    where
        F: Fn(&mut Context<'cx>, &Type) -> Result<Vec<Type>, JobError>,
        G: Fn(&mut Context<'cx>, &Type) -> Result<bool, JobError>,
    {
        match t.deref() {
            TypeInner::DefT(_, def_t) => match def_t.deref() {
                DefTInner::PolyT(
                    deref!(PolyTData {
                        tparams_loc,
                        tparams,
                        t_out,
                        ..
                    }),
                ) => {
                    let mut subst_map = FlowOrdMap::new();
                    for tparam in tparams.iter() {
                        subst_map.insert(
                            tparam.name.dupe(),
                            flow_typing_type::type_::unsoundness::at(
                                flow_typing_type::type_::UnsoundnessKind::Unchecked,
                                tparams_loc.dupe(),
                            ),
                        );
                    }
                    let t_out = type_subst::subst(
                        normalization_cx.cx,
                        None,
                        true,
                        false,
                        Purpose::Normal,
                        &subst_map,
                        t_out.dupe(),
                    );
                    on_concretized_component_normalization(normalization_cx, resolved_elem, t_out)?;
                }
                DefTInner::ReactAbstractComponentT(
                    deref!(ReactAbstractComponentTData {
                        component_kind: ComponentKind::Nominal(renders_id, renders_name, _),
                        renders: renders_super,
                        ..
                    }),
                ) => {
                    let reason = mk_reason(
                        VirtualReasonDesc::RType(renders_name.dupe()),
                        normalization_cx.result_reason.loc().dupe(),
                    );
                    let new_t = Type::new(TypeInner::DefT(
                        reason,
                        DefT::new(DefTInner::RendersT(
                            Rc::new(CanonicalRendersForm::NominalRenders {
                                renders_id: renders_id.dupe(),
                                renders_name: renders_name.dupe(),
                                renders_super: renders_super.dupe(),
                            }),
                            None,
                        )),
                    ));
                    normalization_cx.type_collector.add(new_t);
                }
                DefTInner::ReactAbstractComponentT(
                    deref!(ReactAbstractComponentTData {
                        component_kind: ComponentKind::Structural,
                        renders: render_type,
                        ..
                    }),
                ) => {
                    for concretized in
                        (normalization_cx.concretize)(normalization_cx.cx, render_type)?
                    {
                        on_concretized_renders_normalization(
                            normalization_cx,
                            resolved_elem,
                            concretized,
                        )?;
                    }
                }
                _ => {
                    normalization_cx
                        .type_collector
                        .add(any_t::error(normalization_cx.result_reason.dupe()));
                    merge_error_acc_with_normal_error(
                        normalization_cx,
                        ErrorMessage::EInvalidRendersTypeArgument(Box::new(
                            EInvalidRendersTypeArgumentData {
                                loc: normalization_cx.arg_loc.dupe(),
                                renders_variant: ast_render_variant_of_render_variant(
                                    &normalization_cx.renders_variant,
                                ),
                                invalid_render_type_kind:
                                    InvalidRenderTypeKind::InvalidRendersNonNominalElement(
                                        type_reference_for_error(&t),
                                    ),
                                invalid_types: Vec1::new(type_reference_for_error(resolved_elem)),
                            },
                        )),
                    );
                }
            },
            _ => {
                normalization_cx
                    .type_collector
                    .add(any_t::error(normalization_cx.result_reason.dupe()));
                merge_error_acc_with_normal_error(
                    normalization_cx,
                    ErrorMessage::EInvalidRendersTypeArgument(Box::new(
                        EInvalidRendersTypeArgumentData {
                            loc: normalization_cx.arg_loc.dupe(),
                            renders_variant: ast_render_variant_of_render_variant(
                                &normalization_cx.renders_variant,
                            ),
                            invalid_render_type_kind:
                                InvalidRenderTypeKind::InvalidRendersNonNominalElement(
                                    type_reference_for_error(&t),
                                ),
                            invalid_types: Vec1::new(type_reference_for_error(resolved_elem)),
                        },
                    )),
                );
            }
        }
        Ok(())
    }

    fn on_concretized_bad_non_element_normalization<'cx, F, G>(
        normalization_cx: &mut RenderTypeNormalizationContext<'_, 'cx, F, G>,
        t: Type,
    ) -> Result<(), JobError>
    where
        F: Fn(&mut Context<'cx>, &Type) -> Result<Vec<Type>, JobError>,
        G: Fn(&mut Context<'cx>, &Type) -> Result<bool, JobError>,
    {
        match &*t {
            TypeInner::DefT(_, def_t)
                if matches!(
                    &**def_t,
                    DefTInner::SingletonBoolT { value: false, .. }
                        | DefTInner::NullT(_)
                        | DefTInner::VoidT(_)
                ) =>
            {
                normalization_cx
                    .type_collector
                    .add(any_t::error(normalization_cx.result_reason.dupe()));
                merge_error_acc_with_potential_fixable_error(
                    normalization_cx,
                    (
                        t.dupe(),
                        PotentialFixableErrorKind::InvalidRendersNullVoidFalse,
                    ),
                );
            }
            TypeInner::DefT(_, def_t) if matches!(&**def_t, DefTInner::ArrT(_)) => {
                merge_error_acc_with_potential_fixable_error(
                    normalization_cx,
                    (t.dupe(), PotentialFixableErrorKind::InvalidRendersIterable),
                );
            }
            _ => {
                normalization_cx
                    .type_collector
                    .add(any_t::error(normalization_cx.result_reason.dupe()));
                if (normalization_cx.is_iterable_for_better_error)(normalization_cx.cx, &t)? {
                    merge_error_acc_with_potential_fixable_error(
                        normalization_cx,
                        (t.dupe(), PotentialFixableErrorKind::InvalidRendersIterable),
                    );
                } else {
                    merge_error_acc_with_normal_error(
                        normalization_cx,
                        ErrorMessage::EInvalidRendersTypeArgument(Box::new(
                            EInvalidRendersTypeArgumentData {
                                loc: normalization_cx.arg_loc.dupe(),
                                renders_variant: ast_render_variant_of_render_variant(
                                    &normalization_cx.renders_variant,
                                ),
                                invalid_render_type_kind:
                                    InvalidRenderTypeKind::UncategorizedInvalidRenders,
                                invalid_types: Vec1::new(type_reference_for_error(&t)),
                            },
                        )),
                    );
                }
            }
        }
        Ok(())
    }

    fn on_concretized_element_normalization<'cx, F, G>(
        normalization_cx: &mut RenderTypeNormalizationContext<'_, 'cx, F, G>,
        t: Type,
    ) -> Result<(), JobError>
    where
        F: Fn(&mut Context<'cx>, &Type) -> Result<Vec<Type>, JobError>,
        G: Fn(&mut Context<'cx>, &Type) -> Result<bool, JobError>,
    {
        match &*t {
            TypeInner::GenericT(deref!(GenericTData { .. })) => {
                normalization_cx
                    .type_collector
                    .add(any_t::error(normalization_cx.result_reason.dupe()));
                merge_error_acc_with_normal_error(
                    normalization_cx,
                    ErrorMessage::EInvalidRendersTypeArgument(Box::new(
                        EInvalidRendersTypeArgumentData {
                            loc: normalization_cx.arg_loc.dupe(),
                            renders_variant: ast_render_variant_of_render_variant(
                                &normalization_cx.renders_variant,
                            ),
                            invalid_render_type_kind: InvalidRenderTypeKind::InvalidRendersGenericT,
                            invalid_types: Vec1::new(type_reference_for_error(&t)),
                        },
                    )),
                );
            }
            TypeInner::DefT(reason, def_t) => {
                if let DefTInner::SingletonStrT { value, .. } = &**def_t {
                    if value.as_str() == "svg" {
                        normalization_cx
                            .type_collector
                            .add(Type::new(TypeInner::DefT(
                                reason.dupe(),
                                DefT::new(DefTInner::RendersT(
                                    Rc::new(CanonicalRendersForm::IntrinsicRenders("svg".into())),
                                    None,
                                )),
                            )));
                        return Ok(());
                    }
                }
                on_concretized_bad_non_element_normalization(normalization_cx, t.dupe())?;
            }
            TypeInner::NominalT { nominal_type, .. } => {
                let nominal_id = &nominal_type.nominal_id;
                let nominal_type_args = &nominal_type.nominal_type_args;
                if builtin_react_renders_exactly_nominal_id(normalization_cx.cx).as_ref()
                    == Some(nominal_id)
                {
                    if let Some((_, _, component_t, _)) = nominal_type_args.first() {
                        for concretized in
                            (normalization_cx.concretize)(normalization_cx.cx, component_t)?
                        {
                            on_concretized_component_normalization(
                                normalization_cx,
                                &t,
                                concretized,
                            )?;
                        }
                        return Ok(());
                    }
                }
                on_concretized_bad_non_element_normalization(normalization_cx, t.dupe())?;
            }
            _ => {
                on_concretized_bad_non_element_normalization(normalization_cx, t.dupe())?;
            }
        }
        Ok(())
    }

    fn normalize_render_type_argument<'cx, F, G>(
        cx: &mut Context<'cx>,
        arg_loc: ALoc,
        reason: Reason,
        renders_variant: RendersVariant,
        concretize: F,
        is_iterable_for_better_error: G,
        input: Type,
    ) -> Result<Type, JobError>
    where
        F: Fn(&mut Context<'cx>, &Type) -> Result<Vec<Type>, JobError>,
        G: Fn(&mut Context<'cx>, &Type) -> Result<bool, JobError>,
    {
        let type_collector = TypeCollector::create();
        let mut normalization_cx = RenderTypeNormalizationContext {
            cx,
            type_collector,
            error_acc: ErrorAcc {
                potential_fixable_error_acc: None,
                normal_errors: Vec::new(),
            },
            arg_loc: arg_loc.dupe(),
            result_reason: reason.dupe(),
            renders_variant,
            concretize,
            is_iterable_for_better_error,
        };
        for concretized in (normalization_cx.concretize)(normalization_cx.cx, &input)? {
            on_concretized_element_normalization(&mut normalization_cx, concretized)?;
        }
        let RenderTypeNormalizationContext {
            cx,
            type_collector,
            error_acc,
            renders_variant,
            ..
        } = normalization_cx;
        if let Some((mut invalid_types, kind)) = error_acc.potential_fixable_error_acc {
            invalid_types.reverse();
            add_output_non_speculating(
                cx,
                ErrorMessage::EInvalidRendersTypeArgument(Box::new(
                    EInvalidRendersTypeArgumentData {
                        loc: arg_loc.dupe(),
                        renders_variant: ast_render_variant_of_render_variant(&renders_variant),
                        invalid_render_type_kind: match kind {
                            PotentialFixableErrorKind::InvalidRendersNullVoidFalse => {
                                InvalidRenderTypeKind::InvalidRendersNullVoidFalse
                            }
                            PotentialFixableErrorKind::InvalidRendersIterable => {
                                InvalidRenderTypeKind::InvalidRendersIterable
                            }
                        },
                        invalid_types: Vec1::try_from_vec(
                            invalid_types
                                .into_iter()
                                .map(|type_| type_reference_for_error(&type_))
                                .collect(),
                        )
                        .unwrap(),
                    },
                )),
            );
        }
        for e in error_acc.normal_errors {
            add_output_non_speculating(cx, e.clone());
        }
        let collected = type_collector.collect_to_vec();
        let renders_structural_type = union_of_ts(reason.dupe(), collected, None);
        Ok(Type::new(TypeInner::DefT(
            reason,
            DefT::new(DefTInner::RendersT(
                Rc::new(CanonicalRendersForm::StructuralRenders {
                    renders_variant,
                    renders_structural_type,
                }),
                None,
            )),
        )))
    }

    pub fn mk_non_generic_render_type<'cx, F, G>(
        cx: &mut Context<'cx>,
        arg_loc: ALoc,
        reason: Reason,
        renders_variant: RendersVariant,
        force_post_component: bool,
        concretize: F,
        is_iterable_for_better_error: G,
        t: Type,
    ) -> Type
    where
        F: for<'a> Fn(&mut Context<'a>, &Type) -> Result<Vec<Type>, JobError> + 'static,
        G: for<'a> Fn(&mut Context<'a>, &Type) -> Result<bool, JobError> + 'static,
    {
        let reason_inner = reason.dupe();
        let renders_variant_inner = renders_variant.clone();
        flow_typing_tvar::mk_fully_resolved_lazy(
            cx,
            reason,
            force_post_component,
            move |cx: &mut Context<'_>| {
                cx.run_in_signature_tvar_env(|cx| {
                    normalize_render_type_argument(
                        cx,
                        arg_loc,
                        reason_inner,
                        renders_variant_inner,
                        &concretize,
                        &is_iterable_for_better_error,
                        t,
                    )
                })
            },
        )
    }
}

pub mod callee_recorder {
    use dupe::Dupe;
    use flow_common::reason::Reason;
    use flow_lazy::ContextFamily;
    use flow_typing_flow_js_env::FlowJsEnv;
    use flow_typing_type::type_::CallTData;
    use flow_typing_type::type_::CalleeInstantiation;
    use flow_typing_type::type_::RecordedCallee;
    use flow_typing_type::type_::SpecializedCallee;
    use flow_typing_type::type_::Type;
    use flow_typing_type::type_util::union_of_ts;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Kind {
        Tast,
        SigHelp,
        All,
    }

    fn add_tast(env: &FlowJsEnv, l: Type, specialized_callee: &SpecializedCallee) {
        let l = RecordedCallee {
            t: l,
            instantiation: specialized_callee.instantiation.dupe(),
        };
        match env.speculation_id() {
            Some(id) if Some(id.dupe()) != specialized_callee.init_speculation_state => {
                // It is possible that the call we are inspecting was initiated in a speculative
                // state. It is important to compare with the state during the beginning of the
                // call to determine if this is a true speculative candidate.
                specialized_callee
                    .speculative_candidates
                    .borrow_mut()
                    .push_front((l, id.dupe()));
            }
            _ => {
                specialized_callee.finalized.borrow_mut().push_front(l);
            }
        }
    }

    // For signature-help, we are intereseted in all branches of intersections, so
    // we include intersections in the accumulated result. Note that we discard nested
    // intersection types. These would appear under speculation, so we can effectively
    // enforce this constraint by checking that we are not in a speculation enviornment.
    // Also we skip voided out results in case of optional chaining.
    fn add_signature_help(env: &FlowJsEnv, l: Type, specialized_callee: &SpecializedCallee) {
        if env.speculation_id().is_none() {
            specialized_callee.sig_help.borrow_mut().push_front(l);
        }
    }

    fn do_tast(kind: Kind) -> bool {
        match kind {
            Kind::Tast | Kind::All => true,
            Kind::SigHelp => false,
        }
    }

    fn do_sig_help(kind: Kind) -> bool {
        match kind {
            Kind::All | Kind::SigHelp => true,
            Kind::Tast => false,
        }
    }

    pub fn add_callee(
        env: &FlowJsEnv,
        kind: Kind,
        l: Type,
        specialized_callee: Option<&SpecializedCallee>,
    ) {
        if let Some(specialized_callee) = specialized_callee {
            // Avoid recording results computed during implicit instantiation. We redo the
            // call after the instantiation portion using the concretized results. We will
            // record that latter call result.
            if !env.in_implicit_instantiation() {
                if do_tast(kind) {
                    add_tast(env, l.dupe(), specialized_callee);
                }
                if do_sig_help(kind) {
                    add_signature_help(env, l, specialized_callee);
                }
            }
        }
    }

    pub fn add_call_callee<CX: ContextFamily>(
        env: &FlowJsEnv,
        kind: Kind,
        l: Type,
        call: &CallTData<CX>,
    ) {
        if let flow_typing_type::type_::CallAction::Funcalltype(funcalltype) =
            call.call_action.as_ref()
        {
            add_callee(env, kind, l, funcalltype.call_specialized_callee.as_ref());
        }
    }

    pub fn type_for_sig_help(reason: Reason, specialized_callee: &SpecializedCallee) -> Type {
        let sig_help = specialized_callee.sig_help.borrow();
        union_of_ts(reason, sig_help.iter().cloned().collect(), None)
    }

    pub fn type_for_tast(reason: Reason, specialized_callee: &SpecializedCallee) -> Type {
        let finalized = specialized_callee.finalized.borrow();
        union_of_ts(reason, finalized.iter().map(|c| c.t.dupe()).collect(), None)
    }

    /// The callee's instantiation, when the call settled on a single callee that
    /// came from a polymorphic definition.
    pub fn instantiation_for_tast(
        specialized_callee: &SpecializedCallee,
    ) -> Option<CalleeInstantiation> {
        let finalized = specialized_callee.finalized.borrow();
        match finalized.front() {
            Some(callee) if finalized.len() == 1 => callee.instantiation.dupe(),
            _ => None,
        }
    }

    pub fn type_for_tast_opt(
        reason: Reason,
        specialized_callee: &SpecializedCallee,
    ) -> Option<Type> {
        let finalized = specialized_callee.finalized.borrow();
        if finalized.is_empty() {
            None
        } else {
            Some(union_of_ts(
                reason,
                finalized.iter().map(|c| c.t.dupe()).collect(),
                None,
            ))
        }
    }
}
