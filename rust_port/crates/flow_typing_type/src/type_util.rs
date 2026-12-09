/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Usually types carry enough information about the "reason" for their
//! existence (e.g., position in code, introduction/elimination rules in
//! the type system), so printing the reason provides a good idea of what the
//! type means to the programmer.

use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use dupe::Dupe;
use dupe::IterDupedExt;
use flow_aloc::ALoc;
use flow_aloc::ALocId;
use flow_common::error_ref::ExpressionReferenceData;
use flow_common::reason::Reason;
use flow_common::reason::ReasonDesc;
use flow_common::reason::VirtualReason;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_lazy::ContextFamily;

use crate::type_::ArrLiteral;
use crate::type_::ArrRestTData;
use crate::type_::ArrayElementCompatibilityData;
use crate::type_::AssertionFunctionConsistencyData;
use crate::type_::AssignVarInit;
use crate::type_::AssignVarTarget;
use crate::type_::CallTData;
use crate::type_::ClassExtendsCheckData;
use crate::type_::ClassImplementsCheckData;
use crate::type_::ClassMethodDefinitionData;
use crate::type_::ClassOwnProtoCheckData;
use crate::type_::ComponentRestParamCompatibilityData;
use crate::type_::ConcretizationKind;
use crate::type_::ConcretizeTData;
use crate::type_::ConditionalTData;
use crate::type_::ConformToCommonInterfaceData;
use crate::type_::ConstrainedAssignmentData;
use crate::type_::ConstructorTData;
use crate::type_::Destructor;
use crate::type_::ElemTData;
use crate::type_::EvalMappedTypeData;
use crate::type_::ExtendsUseTData;
use crate::type_::FunCallData;
use crate::type_::FunCallMethodCallee;
use crate::type_::FunCallMethodData;
use crate::type_::FunImplicitReturnData;
use crate::type_::FunMissingArgData;
use crate::type_::FunParamData;
use crate::type_::FunReturnData;
use crate::type_::GenericTData;
use crate::type_::GetElemTData;
use crate::type_::GetEnumTData;
use crate::type_::GetPrivatePropTData;
use crate::type_::GetPropTData;
use crate::type_::HasOwnPropTData;
use crate::type_::IndexedTypeAccessData;
use crate::type_::IndexerKeyCompatibilityData;
use crate::type_::InitFieldData;
use crate::type_::JSXCreateElementData;
use crate::type_::MapTypeTData;
use crate::type_::MappedTypeKeyCompatibilityData;
use crate::type_::MergedDeclarationData;
use crate::type_::MethodTData;
use crate::type_::MixedFlavor;
use crate::type_::OpaqueTypeCustomErrorCompatibilityData;
use crate::type_::OptionalIndexedAccessTData;
use crate::type_::PlaceholderTData;
use crate::type_::PolyTData;
use crate::type_::PolyTKind;
use crate::type_::PositiveTypeGuardConsistencyData;
use crate::type_::PrivateMethodTData;
use crate::type_::PropertyCompatibilityData;
use crate::type_::ROArrayATData;
use crate::type_::ReactCreateElementCallData;
use crate::type_::ReactKitTData;
use crate::type_::RecordCreateData;
use crate::type_::ReposUseTData;
use crate::type_::ResolveSpreadTData;
use crate::type_::RootUseOp;
use crate::type_::SetElemTData;
use crate::type_::SetPrivatePropTData;
use crate::type_::SetPropertyData;
use crate::type_::SpecializeTData;
use crate::type_::StandaloneCallThisData;
use crate::type_::SuperTData;
use crate::type_::SwitchRefinementCheckData;
use crate::type_::TestPropTData;
use crate::type_::ThisInstanceTData;
use crate::type_::ThisTypeAppTData;
use crate::type_::TupleElementCompatibilityData;
use crate::type_::Type;
use crate::type_::TypeAppTData;
use crate::type_::TypeApplicationTarget;
use crate::type_::TypeArgCompatibilityData;
use crate::type_::TypeDestructorT;
use crate::type_::TypeDestructorTInner;
use crate::type_::TypeGuardIncompatibilityData;
use crate::type_::TypeInner;
use crate::type_::TypeStrictnessKind;
use crate::type_::TypeofApplicationData;
use crate::type_::UnionRepresentativeData;
use crate::type_::UseOp;
use crate::type_::UseT;
use crate::type_::UseTInner;
use crate::type_::ValueReference;
use crate::type_::ValueToTypeReferenceTData;
use crate::type_::ValueTypeReferenceData;
use crate::type_::VirtualFrameUseOp;
use crate::type_::VirtualRootUseOp;
use crate::type_::VirtualUseOp;
use crate::type_::VirtualUseOpInner;
use crate::type_::concretize_seen::ConcretizeSeen;
use crate::type_::type_collector::TypeCollector;
use crate::type_::type_or_type_desc;

pub fn reason_of_t(t: &Type) -> &Reason {
    match t.deref() {
        TypeInner::OpenT(tvar) => tvar.reason(),
        TypeInner::AnnotT(reason, _, _) => reason,
        TypeInner::DefT(reason, _) => reason,
        TypeInner::EvalT { defer_use_t, .. } => reason_of_defer_use_t(defer_use_t),
        TypeInner::GenericT(deref!(GenericTData { reason, .. })) => reason,
        TypeInner::PlaceholderT(data) => &data.reason,
        TypeInner::FunProtoT(reason) => reason,
        TypeInner::KeysT(reason, _) => reason,
        TypeInner::TemplateLiteralT { reason, .. } => reason,
        TypeInner::StringMappingT { reason, .. } => reason,
        TypeInner::NamespaceT(namespace) => reason_of_t(&namespace.values_type),
        TypeInner::NullProtoT(reason) => reason,
        TypeInner::ObjProtoT(reason) => reason,
        TypeInner::NominalT { reason, .. } => reason,
        TypeInner::ThisInstanceT(deref!(ThisInstanceTData { reason, .. })) => reason,
        TypeInner::ThisTypeAppT(deref!(ThisTypeAppTData { reason, .. })) => reason,
        TypeInner::TypeAppT(deref!(TypeAppTData { reason, .. })) => reason,
        TypeInner::AnyT(reason, _) => reason,
        TypeInner::UnionT(reason, _) => reason,
        TypeInner::IntersectionT(reason, _) => reason,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConstraintNodeId {
    OpenT(i32),
}

impl ConstraintNodeId {
    pub fn id(self) -> i32 {
        match self {
            Self::OpenT(id) => id,
        }
    }
}

pub fn constraint_node_id(t: &Type) -> Option<ConstraintNodeId> {
    match t.deref() {
        TypeInner::OpenT(tvar) => Some(ConstraintNodeId::OpenT(tvar.id() as i32)),
        _ => None,
    }
}

pub fn reason_of_defer_use_t(defer_use_t: &TypeDestructorT) -> &Reason {
    &defer_use_t.1
}

pub fn desc_of_t(t: &Type) -> Option<&ReasonDesc> {
    reason_of_t(t).desc(true)
}

pub fn loc_of_t(t: &Type) -> &ALoc {
    reason_of_t(t).loc()
}

pub fn def_loc_of_t(t: &Type) -> &ALoc {
    reason_of_t(t).def_loc()
}

// Where to anchor an error-message reference to `t`. Matches how reasons are rendered
// (`friendly::ref_map`): prefer the annotation location so the reference points at where
// the type was written, falling back to the definition location.
pub fn ref_loc_of_t(t: &Type) -> &ALoc {
    let reason = reason_of_t(t);
    reason.annot_loc().unwrap_or(reason.def_loc())
}

// TODO make a type visitor
pub fn mod_reason_of_t(f: &dyn Fn(Reason) -> Reason, t: &Type) -> Type {
    use crate::type_::NamespaceType;
    // Passing `reason.dupe()` keeps the Arc refcount >= 2 while `t` is alive, so `Arc::make_mut`
    // inside `f` cannot mutate the same pointer in place and fool `ptr_eq`.
    macro_rules! mod_r {
        ($reason:expr) => {{
            let new_r = f($reason.dupe());
            if new_r.ptr_eq($reason) {
                return t.dupe();
            }
            new_r
        }};
    }
    match t.deref() {
        TypeInner::OpenT(tvar) => Type::new(TypeInner::OpenT(crate::type_::Tvar::new(
            mod_r!(tvar.reason()),
            tvar.id(),
        ))),
        TypeInner::AnnotT(reason, inner_t, use_desc) => {
            Type::new(TypeInner::AnnotT(mod_r!(reason), inner_t.dupe(), *use_desc))
        }
        TypeInner::DefT(reason, def) => Type::new(TypeInner::DefT(mod_r!(reason), def.dupe())),
        TypeInner::AnyT(reason, src) => Type::new(TypeInner::AnyT(mod_r!(reason), *src)),
        TypeInner::UnionT(reason, rep) => Type::new(TypeInner::UnionT(mod_r!(reason), rep.dupe())),
        TypeInner::IntersectionT(reason, rep) => {
            Type::new(TypeInner::IntersectionT(mod_r!(reason), rep.dupe()))
        }
        TypeInner::EvalT {
            type_,
            defer_use_t,
            id,
        } => {
            let new_defer_use_t = mod_reason_of_defer_use_t(&f, defer_use_t);
            if new_defer_use_t.1.ptr_eq(&defer_use_t.1) {
                return t.dupe();
            }
            Type::new(TypeInner::EvalT {
                type_: type_.dupe(),
                defer_use_t: new_defer_use_t,
                id: id.dupe(),
            })
        }
        TypeInner::GenericT(
            deref!(GenericTData {
                reason,
                name,
                bound,
                no_infer,
                id,
            }),
        ) => Type::new(TypeInner::GenericT(Box::new(GenericTData {
            reason: mod_r!(reason),
            name: name.dupe(),
            bound: bound.dupe(),
            no_infer: *no_infer,
            id: id.clone(),
        }))),
        TypeInner::PlaceholderT(
            deref!(PlaceholderTData {
                reason,
                bound,
                id,
                reached,
            }),
        ) => Type::new(TypeInner::PlaceholderT(Box::new(PlaceholderTData {
            reason: mod_r!(reason),
            bound: bound.dupe(),
            id: *id,
            reached: *reached,
        }))),
        TypeInner::FunProtoT(reason) => Type::new(TypeInner::FunProtoT(mod_r!(reason))),
        TypeInner::KeysT(reason, inner_t) => {
            Type::new(TypeInner::KeysT(mod_r!(reason), inner_t.dupe()))
        }
        TypeInner::TemplateLiteralT {
            reason,
            from_annot,
            quasis,
            types,
        } => Type::new(TypeInner::TemplateLiteralT {
            reason: mod_r!(reason),
            from_annot: *from_annot,
            quasis: quasis.to_vec(),
            types: types.to_vec(),
        }),
        TypeInner::StringMappingT { reason, kind, arg } => Type::new(TypeInner::StringMappingT {
            reason: mod_r!(reason),
            kind: *kind,
            arg: arg.dupe(),
        }),
        TypeInner::NamespaceT(ns) => {
            let values_type = mod_reason_of_t(&f, &ns.values_type);
            if values_type.ptr_eq(&ns.values_type) {
                return t.dupe();
            }
            Type::new(TypeInner::NamespaceT(Rc::new(NamespaceType {
                namespace_symbol: ns.namespace_symbol.dupe(),
                values_type,
                types_tmap: ns.types_tmap.dupe(),
                type_only_values_tmap: ns.type_only_values_tmap.dupe(),
            })))
        }
        TypeInner::NullProtoT(reason) => Type::new(TypeInner::NullProtoT(mod_r!(reason))),
        TypeInner::ObjProtoT(reason) => Type::new(TypeInner::ObjProtoT(mod_r!(reason))),
        TypeInner::NominalT {
            reason,
            nominal_type,
        } => Type::new(TypeInner::NominalT {
            reason: mod_r!(reason),
            nominal_type: nominal_type.dupe(),
        }),
        TypeInner::ThisInstanceT(
            deref!(ThisInstanceTData {
                reason,
                instance,
                is_this,
                subst_name,
            }),
        ) => Type::new(TypeInner::ThisInstanceT(Box::new(ThisInstanceTData {
            reason: mod_r!(reason),
            instance: instance.dupe(),
            is_this: *is_this,
            subst_name: subst_name.dupe(),
        }))),
        TypeInner::ThisTypeAppT(
            deref!(ThisTypeAppTData {
                reason,
                this_t,
                type_,
                targs,
            }),
        ) => Type::new(TypeInner::ThisTypeAppT(Box::new(ThisTypeAppTData {
            reason: mod_r!(reason),
            this_t: this_t.dupe(),
            type_: type_.dupe(),
            targs: targs.dupe(),
        }))),
        TypeInner::TypeAppT(
            deref!(TypeAppTData {
                reason,
                use_op,
                type_,
                targs,
                from_value,
                use_desc,
                strictness_kind,
            }),
        ) => Type::new(TypeInner::TypeAppT(Box::new(TypeAppTData {
            reason: mod_r!(reason),
            use_op: use_op.dupe(),
            type_: type_.dupe(),
            targs: targs.dupe(),
            from_value: *from_value,
            use_desc: *use_desc,
            strictness_kind: *strictness_kind,
        }))),
    }
}

/// Clears literal status on a top-level object or array type.
pub fn non_literal_of_t(t: &Type) -> Type {
    use crate::type_::DefT;
    use crate::type_::DefTInner;
    use crate::type_::ObjType;

    match t.deref() {
        TypeInner::DefT(reason, def)
            if let DefTInner::ArrT(arr) = def.deref()
                && (arr.literal().is_literal() || arr.fresh()) =>
        {
            Type::new(TypeInner::DefT(
                reason.dupe(),
                DefT::new(DefTInner::ArrT(Rc::new(
                    arr.as_ref()
                        .clone()
                        .with_literal(arr.literal().non_literal(), false),
                ))),
            ))
        }
        TypeInner::DefT(reason, def)
            if let DefTInner::ObjT(o) = def.deref()
                && o.literal.is_literal() =>
        {
            Type::new(TypeInner::DefT(
                reason.dupe(),
                DefT::new(DefTInner::ObjT(Rc::new(ObjType {
                    literal: o.literal.non_literal(),
                    ..o.as_ref().clone()
                }))),
            ))
        }
        _ => t.dupe(),
    }
}

/// Like `non_literal_of_t`, and a top-level object type is no longer that of an object literal.
pub fn non_object_literal_of_t(t: &Type) -> Type {
    use crate::type_::DefT;
    use crate::type_::DefTInner;
    use crate::type_::ObjLiteral;
    use crate::type_::ObjType;

    match t.deref() {
        TypeInner::DefT(reason, def) if let DefTInner::ObjT(o) = def.deref() => {
            Type::new(TypeInner::DefT(
                reason.dupe(),
                DefT::new(DefTInner::ObjT(Rc::new(ObjType {
                    literal: ObjLiteral::NonLiteral,
                    ..o.as_ref().clone()
                }))),
            ))
        }
        _ => non_literal_of_t(t),
    }
}

pub fn mod_reason_of_defer_use_t(
    f: &dyn Fn(Reason) -> Reason,
    defer_use_t: &TypeDestructorT,
) -> TypeDestructorT {
    // Passing `defer_use_t.1.dupe()` keeps refcount >= 2 while `defer_use_t` is alive, so
    // `Arc::make_mut` inside `f` cannot mutate the same pointer in place.
    let new_r = f(defer_use_t.1.dupe());
    if new_r.ptr_eq(&defer_use_t.1) {
        return defer_use_t.dupe();
    }
    TypeDestructorT::new(TypeDestructorTInner(
        defer_use_t.0.dupe(),
        new_r,
        defer_use_t.2.dupe(),
    ))
}

pub fn util_use_op_of_use_t<T, CX: ContextFamily>(
    nope: &dyn Fn(&UseT<CX>) -> T,
    util: &dyn Fn(&UseT<CX>, &UseOp, &dyn Fn(UseOp) -> UseT<CX>) -> T,
    u: &UseT<CX>,
) -> T {
    let call_util = |op: &UseOp, make: &dyn Fn(UseOp) -> UseT<CX>| util(u, op, make);

    match u.deref() {
        UseTInner::UseT(op, t) => {
            let t = t.dupe();
            call_util(op, &move |op| UseT::new(UseTInner::UseT(op, t.dupe())))
        }
        UseTInner::ConditionalT(data) => {
            let reason = data.reason.dupe();
            let distributive_tparam_name = data.distributive_tparam_name.clone();
            let infer_tparams = data.infer_tparams.dupe();
            let extends_t = data.extends_t.clone();
            let true_t = data.true_t.clone();
            let narrowed_true_t = data.narrowed_true_t.clone();
            let false_t = data.false_t.clone();
            let tout = data.tout.dupe();
            call_util(&data.use_op, &move |use_op| {
                UseT::new(UseTInner::ConditionalT(Box::new(ConditionalTData {
                    use_op,
                    reason: reason.dupe(),
                    distributive_tparam_name: distributive_tparam_name.clone(),
                    infer_tparams: infer_tparams.dupe(),
                    extends_t: extends_t.clone(),
                    true_t: true_t.clone(),
                    narrowed_true_t: narrowed_true_t.clone(),
                    false_t: false_t.clone(),
                    tout: tout.clone(),
                })))
            })
        }
        UseTInner::CallT(data) => {
            let reason = data.reason.dupe();
            let call_action = data.call_action.clone();
            let return_hint = data.return_hint.clone();
            call_util(&data.use_op, &move |use_op| {
                UseT::new(UseTInner::CallT(Box::new(CallTData {
                    use_op,
                    reason: reason.dupe(),
                    call_action: call_action.clone(),
                    return_hint: return_hint.clone(),
                })))
            })
        }
        UseTInner::MethodT(data) => {
            let r1 = data.reason.dupe();
            let r2 = data.prop_reason.dupe();
            let p = data.propref.clone();
            let f = data.method_action.clone();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::MethodT(Box::new(MethodTData {
                    use_op: op,
                    reason: r1.dupe(),
                    prop_reason: r2.dupe(),
                    propref: p.clone(),
                    method_action: f.clone(),
                })))
            })
        }
        UseTInner::PrivateMethodT(data) => {
            let r1 = data.reason.dupe();
            let r2 = data.prop_reason.dupe();
            let x = data.name.clone();
            let c = data.class_bindings.clone();
            let s = data.static_;
            let a = data.method_action.clone();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::PrivateMethodT(Box::new(PrivateMethodTData {
                    use_op: op,
                    reason: r1.dupe(),
                    prop_reason: r2.dupe(),
                    name: x.clone(),
                    class_bindings: c.clone(),
                    static_: s,
                    method_action: a.clone(),
                })))
            })
        }
        UseTInner::SetPropT(op, r, p, m, w, t, tp) => {
            let r = r.dupe();
            let p = p.clone();
            let m = m.clone();
            let w = w.clone();
            let t = t.clone();
            let tp = tp.clone();
            call_util(op, &move |op| {
                UseT::new(UseTInner::SetPropT(
                    op,
                    r.dupe(),
                    p.clone(),
                    m.clone(),
                    w.clone(),
                    t.clone(),
                    tp.clone(),
                ))
            })
        }
        UseTInner::SetPrivatePropT(data) => {
            let r = data.reason.dupe();
            let s = data.name.clone();
            let m = data.set_mode.clone();
            let c = data.class_bindings.clone();
            let b = data.static_;
            let x = data.write_ctx.clone();
            let t = data.tin.clone();
            let tp = data.tout.clone();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::SetPrivatePropT(Box::new(SetPrivatePropTData {
                    use_op: op,
                    reason: r.dupe(),
                    name: s.clone(),
                    set_mode: m.clone(),
                    class_bindings: c.clone(),
                    static_: b,
                    write_ctx: x.clone(),
                    tin: t.clone(),
                    tout: tp.clone(),
                })))
            })
        }
        UseTInner::GetPropT(data) => {
            let reason = data.reason.dupe();
            let id = data.id.clone();
            let from_annot = data.from_annot;
            let skip_optional = data.skip_optional;
            let propref = data.propref.clone();
            let tout = data.tout.clone();
            let hint = data.hint.clone();
            call_util(&data.use_op, &move |use_op| {
                UseT::new(UseTInner::GetPropT(Box::new(GetPropTData {
                    use_op,
                    reason: reason.dupe(),
                    id: id.clone(),
                    from_annot,
                    skip_optional,
                    propref: propref.clone(),
                    tout: tout.clone(),
                    hint: hint.clone(),
                })))
            })
        }
        UseTInner::TestPropT(data) => {
            let reason = data.reason.dupe();
            let id = data.id;
            let propref = data.propref.clone();
            let tout = data.tout.clone();
            let hint = data.hint.clone();
            call_util(&data.use_op, &move |use_op| {
                UseT::new(UseTInner::TestPropT(Box::new(TestPropTData {
                    use_op,
                    reason: reason.dupe(),
                    id,
                    propref: propref.clone(),
                    tout: tout.clone(),
                    hint: hint.clone(),
                })))
            })
        }
        UseTInner::GetPrivatePropT(data) => {
            let r = data.reason.dupe();
            let s = data.name.clone();
            let c = data.class_bindings.clone();
            let b = data.static_;
            let t = data.tout.clone();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::GetPrivatePropT(Box::new(GetPrivatePropTData {
                    use_op: op,
                    reason: r.dupe(),
                    name: s.clone(),
                    class_bindings: c.clone(),
                    static_: b,
                    tout: t.clone(),
                })))
            })
        }
        UseTInner::SetElemT(data) => {
            let r = data.reason.dupe();
            let t1 = data.key_t.clone();
            let m = data.set_mode.clone();
            let wr_ctx = data.write_ctx;
            let t2 = data.tin.clone();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::SetElemT(Box::new(SetElemTData {
                    use_op: op,
                    reason: r.dupe(),
                    key_t: t1.clone(),
                    set_mode: m.clone(),
                    write_ctx: wr_ctx,
                    tin: t2.clone(),
                })))
            })
        }
        UseTInner::GetElemT(data) => {
            let reason = data.reason.dupe();
            let id = data.id.clone();
            let from_annot = data.from_annot;
            let skip_optional = data.skip_optional;
            let access_iterables = data.access_iterables;
            let key_t = data.key_t.clone();
            let tout = data.tout.clone();
            call_util(&data.use_op, &move |use_op| {
                UseT::new(UseTInner::GetElemT(Box::new(GetElemTData {
                    use_op,
                    reason: reason.dupe(),
                    id: id.clone(),
                    from_annot,
                    skip_optional,
                    access_iterables,
                    key_t: key_t.clone(),
                    tout: tout.clone(),
                })))
            })
        }
        UseTInner::OptionalIndexedAccessT(data) => {
            let reason = data.reason.dupe();
            let index = data.index.clone();
            let tout = data.tout.dupe();
            call_util(&data.use_op, &move |use_op| {
                UseT::new(UseTInner::OptionalIndexedAccessT(Box::new(
                    OptionalIndexedAccessTData {
                        use_op,
                        reason: reason.dupe(),
                        index: index.clone(),
                        tout: tout.dupe(),
                    },
                )))
            })
        }
        UseTInner::ReposLowerT {
            reason,
            use_desc,
            use_t: inner_use_t,
        } => {
            let reason = reason.dupe();
            let use_desc = *use_desc;

            util_use_op_of_use_t(
                &|_| nope(u),
                &|_, inner_op, inner_make| {
                    util(u, inner_op, &|new_op| {
                        UseT::new(UseTInner::ReposLowerT {
                            reason: reason.dupe(),
                            use_desc,
                            use_t: Box::new(inner_make(new_op)),
                        })
                    })
                },
                inner_use_t.as_ref(),
            )
        }
        UseTInner::ReposUseT(data) => {
            let r = data.reason.dupe();
            let d = data.use_desc;
            let t = data.type_.dupe();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::ReposUseT(Box::new(ReposUseTData {
                    reason: r.dupe(),
                    use_desc: d,
                    use_op: op,
                    type_: t.dupe(),
                })))
            })
        }
        UseTInner::ConstructorT(data) => {
            let reason = data.reason.dupe();
            let targs = data.targs.clone();
            let args = data.args.clone();
            let tout = data.tout.clone();
            let return_hint = data.return_hint.clone();
            let specialized_ctor = data.specialized_ctor.clone();
            call_util(&data.use_op, &move |use_op| {
                UseT::new(UseTInner::ConstructorT(Box::new(ConstructorTData {
                    use_op,
                    reason: reason.dupe(),
                    targs: targs.clone(),
                    args: args.clone(),
                    tout: tout.clone(),
                    return_hint: return_hint.clone(),
                    specialized_ctor: specialized_ctor.clone(),
                })))
            })
        }
        UseTInner::SuperT(data) => {
            let r = data.reason.dupe();
            let i = data.derived_type.clone();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::SuperT(Box::new(SuperTData {
                    use_op: op,
                    reason: r.dupe(),
                    derived_type: i.clone(),
                })))
            })
        }
        UseTInner::ImplementsT(op, t) => {
            let t = t.dupe();
            call_util(op, &move |op| {
                UseT::new(UseTInner::ImplementsT(op, t.dupe()))
            })
        }
        UseTInner::ToStringT {
            orig_t,
            reason,
            t_out,
        } => {
            let orig_t = orig_t.dupe();
            let reason = reason.dupe();

            util_use_op_of_use_t(
                &|_| nope(u),
                &|_, inner_op, inner_make| {
                    util(u, inner_op, &|new_op| {
                        UseT::new(UseTInner::ToStringT {
                            orig_t: orig_t.dupe(),
                            reason: reason.dupe(),
                            t_out: Box::new(inner_make(new_op)),
                        })
                    })
                },
                t_out.as_ref(),
            )
        }
        UseTInner::SpecializeT(data) => {
            let r1 = data.reason.dupe();
            let r2 = data.reason2.dupe();
            let ts = data.targs.clone();
            let upper = data.upper.clone();
            let from_value = data.from_value;
            let strictness_kind = data.strictness_kind;
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::SpecializeT(Box::new(SpecializeTData {
                    use_op: op,
                    reason: r1.dupe(),
                    reason2: r2.dupe(),
                    targs: ts.clone(),
                    upper: upper.clone(),
                    from_value,
                    strictness_kind,
                })))
            })
        }
        UseTInner::ConcretizeTypeAppsT(u_inner, deref!((ts1, b1, op, r1, s1)), x2, b2) => {
            let u_inner = u_inner.clone();
            let ts1 = ts1.clone();
            let b1 = *b1;
            let r1 = r1.dupe();
            let s1 = *s1;
            let x2 = x2.clone();
            let b2 = *b2;
            call_util(op, &move |op| {
                UseT::new(UseTInner::ConcretizeTypeAppsT(
                    u_inner.clone(),
                    Box::new((ts1.clone(), b1, op, r1.dupe(), s1)),
                    x2.clone(),
                    b2,
                ))
            })
        }
        UseTInner::ArrRestT(data) => {
            let literal = data.literal;
            let r = data.reason.dupe();
            let i = data.index;
            let t = data.tout.clone();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::ArrRestT(Box::new(ArrRestTData {
                    literal,
                    use_op: op,
                    reason: r.dupe(),
                    index: i,
                    tout: t.clone(),
                })))
            })
        }
        UseTInner::HasOwnPropT(data) => {
            let r = data.reason.dupe();
            let t = data.type_.clone();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::HasOwnPropT(Box::new(HasOwnPropTData {
                    use_op: op,
                    reason: r.dupe(),
                    type_: t.clone(),
                })))
            })
        }
        UseTInner::GetKeysT {
            reason: r,
            use_op,
            t_out,
            include_symbols,
        } => {
            let r = r.dupe();
            let t_out = t_out.as_ref().dupe();
            let include_symbols = *include_symbols;
            call_util(use_op, &move |op| {
                UseT::new(UseTInner::GetKeysT {
                    reason: r.dupe(),
                    use_op: op.dupe(),
                    t_out: Box::new(mod_use_op_of_use_t(|_| op.dupe(), &t_out)),
                    include_symbols,
                })
            })
        }
        UseTInner::GetKeysDictKeyT {
            reason: r,
            t_out: inner_use_t,
            include_symbols,
        } => {
            let r = r.dupe();
            let include_symbols = *include_symbols;

            util_use_op_of_use_t(
                &|_| nope(u),
                &|_, inner_op, inner_make| {
                    util(u, inner_op, &|new_op| {
                        UseT::new(UseTInner::GetKeysDictKeyT {
                            reason: r.dupe(),
                            t_out: Box::new(inner_make(new_op)),
                            include_symbols,
                        })
                    })
                },
                inner_use_t.as_ref(),
            )
        }
        UseTInner::GetDictValuesT(r, use_op, t_out) => {
            let r = r.dupe();
            let t_out = t_out.as_ref().dupe();
            call_util(use_op, &move |op| {
                UseT::new(UseTInner::GetDictValuesT(
                    r.dupe(),
                    op,
                    Box::new(t_out.dupe()),
                ))
            })
        }
        UseTInner::ElemT(data) => {
            let reason = data.reason.dupe();
            let obj = data.obj.dupe();
            let action = data.action.clone();
            call_util(&data.use_op, &move |use_op| {
                UseT::new(UseTInner::ElemT(Box::new(ElemTData {
                    use_op,
                    reason: reason.dupe(),
                    obj: obj.dupe(),
                    action: action.clone(),
                })))
            })
        }
        UseTInner::ObjKitT(op, r, x, y, t) => {
            let r = r.dupe();
            let x = x.clone();
            let y = y.clone();
            let t = t.clone();
            call_util(op, &move |op| {
                UseT::new(UseTInner::ObjKitT(
                    op,
                    r.dupe(),
                    x.clone(),
                    y.clone(),
                    t.clone(),
                ))
            })
        }
        UseTInner::ReactKitT(data) => {
            let r = data.reason.dupe();
            let t = data.tool.clone();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::ReactKitT(Box::new(ReactKitTData {
                    use_op: op,
                    reason: r.dupe(),
                    tool: t.clone(),
                })))
            })
        }
        UseTInner::ResolveSpreadT(data) => {
            let r = data.reason.dupe();
            let s = data.resolve_spread_type.clone();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::ResolveSpreadT(Box::new(ResolveSpreadTData {
                    use_op: op,
                    reason: r.dupe(),
                    resolve_spread_type: s.clone(),
                })))
            })
        }
        UseTInner::ExtendsUseT(data) => {
            let r = data.reason.dupe();
            let ts = data.targs.clone();
            let chain = data.chain.dupe();
            let a = data.true_t.dupe();
            let b = data.false_t.dupe();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::ExtendsUseT(Box::new(ExtendsUseTData {
                    use_op: op,
                    reason: r.dupe(),
                    targs: ts.clone(),
                    chain: chain.dupe(),
                    true_t: a.dupe(),
                    false_t: b.dupe(),
                })))
            })
        }
        UseTInner::MapTypeT(data) => {
            let r = data.reason.dupe();
            let k = data.type_map.clone();
            let t = data.tout.dupe();
            call_util(&data.use_op, &move |op| {
                UseT::new(UseTInner::MapTypeT(Box::new(MapTypeTData {
                    use_op: op,
                    reason: r.dupe(),
                    type_map: k.clone(),
                    tout: t.dupe(),
                })))
            })
        }
        UseTInner::ValueToTypeReferenceT(data) => {
            let reason = data.reason.dupe();
            let kind = data.kind.clone();
            let from_typeapp = data.from_typeapp;
            let strictness_kind = data.strictness_kind;
            let tout = data.tout.dupe();
            call_util(&data.use_op, &move |use_op| {
                UseT::new(UseTInner::ValueToTypeReferenceT(Box::new(
                    ValueToTypeReferenceTData {
                        use_op,
                        reason: reason.dupe(),
                        kind: kind.clone(),
                        from_typeapp,
                        strictness_kind,
                        tout: tout.dupe(),
                    },
                )))
            })
        }
        UseTInner::GetEnumT(data) => {
            let loc = data.loc.dupe();
            let orig_t = data.orig_t.dupe();
            let kind = data.kind.clone();
            let collector = data.collector.dupe();
            call_util(&data.use_op, &move |use_op| {
                UseT::new(UseTInner::GetEnumT(Box::new(GetEnumTData {
                    use_op,
                    loc: loc.dupe(),
                    orig_t: orig_t.dupe(),
                    kind: kind.clone(),
                    collector: collector.dupe(),
                })))
            })
        }
        UseTInner::CallElemT(..)
        | UseTInner::GetStaticsT(..)
        | UseTInner::GetProtoT(_, _)
        | UseTInner::MixinT(_, _)
        | UseTInner::ConvertEmptyPropsToMixedT(_, _)
        | UseTInner::DeepReadOnlyT(_, _, _)
        | UseTInner::HooklikeT(_, _)
        | UseTInner::FilterOptionalT(_, _, _)
        | UseTInner::FilterMaybeT(_, _, _)
        | UseTInner::ThisSpecializeT(_, _, _)
        | UseTInner::LookupT(..)
        | UseTInner::ObjRestT(_, _, _, _, _)
        | UseTInner::ObjTestProtoT(_, _)
        | UseTInner::GetValuesT(_, _)
        | UseTInner::ConcretizeT(..)
        | UseTInner::CondT(..)
        | UseTInner::ResolveUnionT(..)
        | UseTInner::ExitRendersT { .. }
        | UseTInner::SealGenericT(..)
        | UseTInner::EvalTypeDestructorT(..) => nope(u),
    }
}

pub fn is_in_common_interface_conformance_check(use_op: &UseOp) -> bool {
    use crate::type_::VirtualRootUseOp;
    use crate::type_::root_of_use_op;
    matches!(
        root_of_use_op(use_op),
        VirtualRootUseOp::ConformToCommonInterface(_)
    )
}

pub fn use_op_of_use_t<CX: ContextFamily>(u: &UseT<CX>) -> Option<UseOp> {
    util_use_op_of_use_t(&|_| None, &|_, op, _| Some(op.dupe()), u)
}

pub fn mod_use_op_of_use_t<F, CX: ContextFamily>(f: F, u: &UseT<CX>) -> UseT<CX>
where
    F: Fn(&UseOp) -> UseOp,
{
    util_use_op_of_use_t(
        &|u| u.dupe(),
        &|u, op, make| {
            let op_prime = f(op);
            if op_prime.ptr_eq(op) {
                u.dupe()
            } else {
                make(op_prime)
            }
        },
        u,
    )
}

pub fn mod_root_of_use_op<F>(f: F, use_op: &UseOp) -> UseOp
where
    F: Fn(&RootUseOp) -> RootUseOp,
{
    match use_op.deref() {
        VirtualUseOpInner::Op(root) => VirtualUseOp::op(f(root)),
        VirtualUseOpInner::Frame(frame, inner) => {
            VirtualUseOp::frame(frame.clone(), mod_root_of_use_op(f, inner))
        }
    }
}

pub fn mod_loc_of_virtual_use_op<L, M, F>(f: &F, use_op: VirtualUseOp<L>) -> VirtualUseOp<M>
where
    F: Fn(L) -> M + Clone,
    L: Clone + Dupe + PartialEq + Eq + PartialOrd + Ord,
    M: Clone + Dupe + PartialEq + Eq + PartialOrd + Ord,
{
    let mod_reason = |r: VirtualReason<L>| -> VirtualReason<M> { r.map_locs(|l: &L| f(l.dupe())) };

    fn mod_loc_of_root_use_op<L, M, F, FR, FU>(
        f: &F,
        mod_reason: &FR,
        mod_loc_of_virtual_use_op_rec: &FU,
        root: VirtualRootUseOp<L>,
    ) -> VirtualRootUseOp<M>
    where
        F: Fn(L) -> M + Clone,
        FR: Fn(VirtualReason<L>) -> VirtualReason<M>,
        FU: Fn(VirtualUseOp<L>) -> VirtualUseOp<M>,
        L: Dupe + PartialOrd + Ord + PartialEq + Eq,
        M: Dupe + PartialOrd + Ord + PartialEq + Eq,
    {
        use VirtualRootUseOp::*;

        let mod_value = |value: ValueReference<L>| match value {
            ValueReference::Expression(deref!(ExpressionReferenceData { loc, kind })) => {
                ValueReference::Expression(Box::new(ExpressionReferenceData { loc: f(loc), kind }))
            }
            ValueReference::Reason(reason) => ValueReference::Reason(mod_reason(reason)),
            ValueReference::Type(deref!(ValueTypeReferenceData { loc, type_desc })) => {
                ValueReference::Type(Box::new(ValueTypeReferenceData {
                    loc: f(loc),
                    type_desc: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), type_desc),
                }))
            }
        };

        match root {
            InitField(
                deref!(InitFieldData {
                    op,
                    field,
                    body: ExpressionReferenceData { loc, kind },
                }),
            ) => InitField(Box::new(InitFieldData {
                op: mod_reason(op),
                field,
                body: ExpressionReferenceData { loc: f(loc), kind },
            })),
            ObjectAddComputedProperty { op } => ObjectAddComputedProperty { op: mod_reason(op) },
            ObjectSpread { op } => ObjectSpread { op: mod_value(op) },
            ObjectRest { op } => ObjectRest { op: mod_reason(op) },
            ObjectChain { op } => ObjectChain { op: mod_reason(op) },
            AssignVar { var, init } => AssignVar {
                var: var.map(|deref!(target)| {
                    Box::new(match target {
                        AssignVarTarget::Variable(reason) => {
                            AssignVarTarget::Variable(mod_reason(reason))
                        }
                        AssignVarTarget::Annotation(t) => AssignVarTarget::Annotation(
                            type_or_type_desc::map_loc(|l: &L| f(l.dupe()), t),
                        ),
                        AssignVarTarget::Pattern { reason, annot } => AssignVarTarget::Pattern {
                            reason: mod_reason(reason),
                            annot: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), annot),
                        },
                    })
                }),
                init: match init {
                    AssignVarInit::Expression(deref!(ExpressionReferenceData { loc, kind })) => {
                        AssignVarInit::Expression(Box::new(ExpressionReferenceData {
                            loc: f(loc),
                            kind,
                        }))
                    }
                    AssignVarInit::Reason(reason) => AssignVarInit::Reason(mod_reason(reason)),
                    AssignVarInit::Type(deref!(ValueTypeReferenceData { loc, type_desc })) => {
                        AssignVarInit::Type(Box::new(ValueTypeReferenceData {
                            loc: f(loc),
                            type_desc: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), type_desc),
                        }))
                    }
                },
            },
            Cast {
                lower: deref!(ExpressionReferenceData { loc, kind }),
                upper: deref!(upper),
            } => Cast {
                lower: Box::new(ExpressionReferenceData { loc: f(loc), kind }),
                upper: Box::new(type_or_type_desc::map_loc(|l: &L| f(l.dupe()), upper)),
            },
            ClassExtendsCheck(
                deref!(ClassExtendsCheckData {
                    def_loc,
                    def,
                    extends_loc,
                    extends,
                }),
            ) => ClassExtendsCheck(Box::new(ClassExtendsCheckData {
                def_loc: f(def_loc),
                def: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), def),
                extends_loc: f(extends_loc),
                extends: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), extends),
            })),
            ClassMethodDefinition(
                deref!(ClassMethodDefinitionData {
                    def_loc,
                    method_name,
                    name,
                }),
            ) => ClassMethodDefinition(Box::new(ClassMethodDefinitionData {
                def_loc: f(def_loc),
                method_name,
                name: mod_reason(name),
            })),
            ClassImplementsCheck(
                deref!(ClassImplementsCheckData {
                    def,
                    name,
                    implements_loc,
                    implements,
                }),
            ) => ClassImplementsCheck(Box::new(ClassImplementsCheckData {
                def: mod_reason(def),
                name: mod_reason(name),
                implements_loc: f(implements_loc),
                implements: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), implements),
            })),
            ClassOwnProtoCheck(
                deref!(ClassOwnProtoCheckData {
                    own_loc,
                    proto_loc,
                    prop,
                }),
            ) => ClassOwnProtoCheck(Box::new(ClassOwnProtoCheckData {
                prop,
                own_loc: own_loc.map(f),
                proto_loc: proto_loc.map(f),
            })),
            Coercion(
                deref!(crate::type_::CoercionData {
                    from: ExpressionReferenceData { loc, kind },
                    target,
                }),
            ) => Coercion(Box::new(crate::type_::CoercionData {
                from: ExpressionReferenceData { loc: f(loc), kind },
                target: f(target),
            })),
            ConformToCommonInterface(
                deref!(ConformToCommonInterfaceData {
                    self_sig_loc,
                    self_module_loc,
                    originate_from_import,
                }),
            ) => ConformToCommonInterface(Box::new(ConformToCommonInterfaceData {
                self_sig_loc: f(self_sig_loc),
                self_module_loc: f(self_module_loc),
                originate_from_import,
            })),
            MergedDeclaration(
                deref!(MergedDeclarationData {
                    conflict,
                    first_decl_loc,
                    first_decl,
                    current_decl,
                }),
            ) => MergedDeclaration(Box::new(MergedDeclarationData {
                conflict: conflict.dupe(),
                first_decl_loc: f(first_decl_loc),
                first_decl: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), first_decl),
                current_decl: mod_reason(current_decl),
            })),
            DeclareComponentRef { op } => DeclareComponentRef { op: mod_reason(op) },
            DeleteProperty(
                deref!(crate::type_::PropertyOpData {
                    lhs,
                    prop: ExpressionReferenceData { loc, kind },
                }),
            ) => DeleteProperty(Box::new(crate::type_::PropertyOpData {
                lhs: mod_reason(lhs),
                prop: ExpressionReferenceData { loc: f(loc), kind },
            })),
            DeleteVar {
                var: deref!(ExpressionReferenceData { loc, kind }),
            } => DeleteVar {
                var: Box::new(ExpressionReferenceData { loc: f(loc), kind }),
            },
            FunCall(
                deref!(FunCallData {
                    op,
                    fn_,
                    args,
                    implicit_instantiation_reference,
                    local,
                }),
            ) => FunCall(Box::new(FunCallData {
                local,
                op: mod_reason(op),
                fn_: mod_value(fn_),
                args: args.iter().map(|a| mod_value(a.clone())).collect(),
                implicit_instantiation_reference,
            })),
            FunCallMethod(
                deref!(FunCallMethodData {
                    op,
                    fn_,
                    args,
                    prop,
                    implicit_instantiation_reference,
                    local,
                }),
            ) => FunCallMethod(Box::new(FunCallMethodData {
                local,
                op: mod_reason(op),
                fn_: match fn_ {
                    FunCallMethodCallee::Expression(
                        deref!(ExpressionReferenceData { loc, kind }),
                    ) => FunCallMethodCallee::Expression(Box::new(ExpressionReferenceData {
                        loc: f(loc),
                        kind,
                    })),
                    FunCallMethodCallee::Method(name) => FunCallMethodCallee::Method(name),
                },
                prop: mod_reason(prop),
                args: args.iter().map(|a| mod_value(a.clone())).collect(),
                implicit_instantiation_reference,
            })),
            FunReturnStatement { value } => FunReturnStatement {
                value: mod_value(value),
            },
            FunImplicitReturn(
                deref!(FunImplicitReturnData {
                    fn_loc,
                    fn_kind,
                    upper,
                    upper_t,
                    type_guard,
                }),
            ) => FunImplicitReturn(Box::new(FunImplicitReturnData {
                fn_loc: f(fn_loc),
                fn_kind,
                upper: mod_reason(upper),
                upper_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), upper_t),
                type_guard,
            })),
            GeneratorYield { value } => GeneratorYield {
                value: mod_value(value),
            },
            GetExport(value) => GetExport(mod_value(value)),
            GetProperty(value) => GetProperty(mod_value(value)),
            IndexedTypeAccess(
                deref!(IndexedTypeAccessData {
                    index_loc,
                    object,
                    index,
                }),
            ) => IndexedTypeAccess(Box::new(IndexedTypeAccessData {
                index_loc: f(index_loc),
                object: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), object),
                index: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), index),
            })),
            InferBoundCompatibilityCheck { bound, infer } => InferBoundCompatibilityCheck {
                bound: mod_reason(bound),
                infer: mod_reason(infer),
            },
            JSXCreateElement(
                deref!(JSXCreateElementData {
                    op,
                    component,
                    implicit_instantiation_reference,
                }),
            ) => JSXCreateElement(Box::new(JSXCreateElementData {
                op: mod_reason(op),
                component: mod_reason(component),
                implicit_instantiation_reference,
            })),
            ReactCreateElementCall(
                deref!(ReactCreateElementCallData {
                    op,
                    component,
                    children,
                    implicit_instantiation_reference,
                }),
            ) => ReactCreateElementCall(Box::new(ReactCreateElementCallData {
                op: mod_reason(op),
                component: mod_reason(component),
                children: f(children),
                implicit_instantiation_reference,
            })),
            ReactGetIntrinsic { literal } => ReactGetIntrinsic {
                literal: mod_value(literal),
            },
            RecordCreate(
                deref!(RecordCreateData {
                    op,
                    constructor: ExpressionReferenceData { loc, kind },
                    properties,
                }),
            ) => RecordCreate(Box::new(RecordCreateData {
                op: mod_reason(op),
                constructor: ExpressionReferenceData { loc: f(loc), kind },
                properties: f(properties),
            })),
            Speculation(op) => {
                Speculation(Arc::new(mod_loc_of_virtual_use_op_rec(op.as_ref().clone())))
            }
            TypeApplication { type_ } => TypeApplication {
                type_: match type_ {
                    TypeApplicationTarget::Reason(reason) => {
                        TypeApplicationTarget::Reason(mod_reason(reason))
                    }
                    TypeApplicationTarget::Typeof(
                        deref!(TypeofApplicationData { reason, name }),
                    ) => TypeApplicationTarget::Typeof(Box::new(TypeofApplicationData {
                        reason: mod_reason(reason),
                        name,
                    })),
                },
            },
            MakeReadOnly { loc: deref!(loc) } => MakeReadOnly {
                loc: Box::new(f(loc)),
            },
            SetProperty(
                deref!(SetPropertyData {
                    lhs,
                    prop: ExpressionReferenceData {
                        loc: prop_loc,
                        kind: prop_kind,
                    },
                    value: ExpressionReferenceData { loc, kind },
                }),
            ) => SetProperty(Box::new(SetPropertyData {
                lhs: mod_reason(lhs),
                prop: ExpressionReferenceData {
                    loc: f(prop_loc),
                    kind: prop_kind,
                },
                value: ExpressionReferenceData { loc: f(loc), kind },
            })),
            UpdateProperty(
                deref!(crate::type_::PropertyOpData {
                    lhs,
                    prop: ExpressionReferenceData { loc, kind },
                }),
            ) => UpdateProperty(Box::new(crate::type_::PropertyOpData {
                lhs: mod_reason(lhs),
                prop: ExpressionReferenceData { loc: f(loc), kind },
            })),
            SwitchRefinementCheck(deref!(SwitchRefinementCheckData { test, discriminant })) => {
                SwitchRefinementCheck(Box::new(SwitchRefinementCheckData {
                    test: f(test),
                    discriminant: f(discriminant),
                }))
            }
            EvalMappedType(
                deref!(EvalMappedTypeData {
                    mapped_type_loc,
                    mapped_type,
                }),
            ) => EvalMappedType(Box::new(EvalMappedTypeData {
                mapped_type_loc: f(mapped_type_loc),
                mapped_type: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), mapped_type),
            })),
            TypeGuardIncompatibility(
                deref!(TypeGuardIncompatibilityData {
                    guard_type_loc,
                    guard_type_reference_loc,
                    guard_type,
                    param_name,
                }),
            ) => TypeGuardIncompatibility(Box::new(TypeGuardIncompatibilityData {
                guard_type_loc: f(guard_type_loc),
                guard_type_reference_loc: f(guard_type_reference_loc),
                guard_type: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), guard_type),
                param_name,
            })),
            RenderTypeInstantiation { render_type } => RenderTypeInstantiation {
                render_type: mod_reason(render_type),
            },
            ComponentRestParamCompatibility(
                deref!(ComponentRestParamCompatibilityData {
                    rest_param_loc,
                    rest_param,
                }),
            ) => ComponentRestParamCompatibility(Box::new(ComponentRestParamCompatibilityData {
                rest_param_loc: f(rest_param_loc),
                rest_param: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), rest_param),
            })),
            PositiveTypeGuardConsistency(
                deref!(PositiveTypeGuardConsistencyData {
                    reason,
                    return_expression: ExpressionReferenceData { loc, kind },
                    param_loc,
                    param_name,
                    guard_type_reference_loc,
                    guard_type,
                    is_return_false_statement,
                }),
            ) => PositiveTypeGuardConsistency(Box::new(PositiveTypeGuardConsistencyData {
                reason: mod_reason(reason),
                return_expression: ExpressionReferenceData { loc: f(loc), kind },
                param_loc: f(param_loc),
                param_name,
                guard_type_reference_loc: f(guard_type_reference_loc),
                guard_type: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), guard_type),
                is_return_false_statement,
            })),
            AssertionFunctionConsistency(
                deref!(AssertionFunctionConsistencyData {
                    exit_reason,
                    param_loc,
                    param_name,
                    guard_type_reference_loc,
                    guard_type,
                    implicit_return,
                }),
            ) => AssertionFunctionConsistency(Box::new(AssertionFunctionConsistencyData {
                exit_reason: mod_reason(exit_reason),
                param_loc: f(param_loc),
                param_name,
                guard_type_reference_loc: f(guard_type_reference_loc),
                guard_type: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), guard_type),
                implicit_return,
            })),
            UnknownUse => UnknownUse,
        }
    }

    fn mod_loc_of_frame_use_op<L, M, F, FR>(
        f: &F,
        mod_reason: &FR,
        frame: VirtualFrameUseOp<L>,
    ) -> VirtualFrameUseOp<M>
    where
        F: Fn(L) -> M + Clone,
        FR: Fn(VirtualReason<L>) -> VirtualReason<M>,
        L: Clone + Dupe + PartialEq + Eq + PartialOrd + Ord,
        M: Clone + Dupe + PartialEq + Eq + PartialOrd + Ord,
    {
        use VirtualFrameUseOp::*;

        match frame {
            ConstrainedAssignment(
                deref!(ConstrainedAssignmentData {
                    name,
                    declaration,
                    providers,
                }),
            ) => ConstrainedAssignment(Box::new(ConstrainedAssignmentData {
                name,
                declaration: f(declaration),
                providers: providers.iter().map(|p| f(p.dupe())).collect(),
            })),
            ReactDeepReadOnly(deref!((loc, l))) => ReactDeepReadOnly(Box::new((f(loc), l))),
            ArrayElementCompatibility(
                deref!(ArrayElementCompatibilityData {
                    lower,
                    upper,
                    lower_t,
                    upper_t,
                }),
            ) => ArrayElementCompatibility(Box::new(ArrayElementCompatibilityData {
                lower: mod_reason(lower),
                upper: mod_reason(upper),
                lower_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), lower_t),
                upper_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), upper_t),
            })),
            FunCompatibility { lower, upper } => FunCompatibility {
                lower: mod_reason(lower),
                upper: mod_reason(upper),
            },
            StandaloneCallThis(
                deref!(StandaloneCallThisData {
                    op,
                    fn_,
                    receiver_loc,
                    receiver: deref!(receiver),
                }),
            ) => StandaloneCallThis(Box::new(StandaloneCallThisData {
                op: mod_reason(op),
                fn_: match fn_ {
                    ValueReference::Expression(deref!(ExpressionReferenceData { loc, kind })) => {
                        ValueReference::Expression(Box::new(ExpressionReferenceData {
                            loc: f(loc),
                            kind,
                        }))
                    }
                    ValueReference::Reason(reason) => ValueReference::Reason(mod_reason(reason)),
                    ValueReference::Type(deref!(ValueTypeReferenceData { loc, type_desc })) => {
                        ValueReference::Type(Box::new(ValueTypeReferenceData {
                            loc: f(loc),
                            type_desc: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), type_desc),
                        }))
                    }
                },
                receiver_loc: f(receiver_loc),
                receiver: Box::new(type_or_type_desc::map_loc(|l: &L| f(l.dupe()), receiver)),
            })),
            FunMissingArg(deref!(FunMissingArgData { n, op, def, def_t })) => {
                FunMissingArg(Box::new(FunMissingArgData {
                    n,
                    op: mod_reason(op),
                    def: mod_reason(def),
                    def_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), def_t),
                }))
            }
            FunParam(
                deref!(FunParamData {
                    n,
                    name,
                    lower,
                    upper,
                    lower_t,
                    upper_t,
                }),
            ) => FunParam(Box::new(FunParamData {
                n,
                name,
                lower: mod_reason(lower),
                upper: mod_reason(upper),
                lower_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), lower_t),
                upper_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), upper_t),
            })),
            FunRestParam { lower, upper } => FunRestParam {
                lower: mod_reason(lower),
                upper: mod_reason(upper),
            },
            FunReturn(
                deref!(FunReturnData {
                    lower,
                    upper,
                    lower_t,
                    upper_t,
                }),
            ) => FunReturn(Box::new(FunReturnData {
                lower: mod_reason(lower),
                upper: mod_reason(upper),
                lower_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), lower_t),
                upper_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), upper_t),
            })),
            ImplicitTypeParam => ImplicitTypeParam,
            IndexerKeyCompatibility(
                deref!(IndexerKeyCompatibilityData {
                    lower,
                    upper,
                    lower_t,
                    upper_t,
                }),
            ) => IndexerKeyCompatibility(Box::new(IndexerKeyCompatibilityData {
                lower: mod_reason(lower),
                upper: mod_reason(upper),
                lower_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), lower_t),
                upper_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), upper_t),
            })),
            OpaqueTypeLowerBoundCompatibility { lower, upper } => {
                OpaqueTypeLowerBoundCompatibility {
                    lower: mod_reason(lower),
                    upper: mod_reason(upper),
                }
            }
            OpaqueTypeUpperBoundCompatibility { lower, upper } => {
                OpaqueTypeUpperBoundCompatibility {
                    lower: mod_reason(lower),
                    upper: mod_reason(upper),
                }
            }
            OpaqueTypeCustomErrorCompatibility(
                deref!(OpaqueTypeCustomErrorCompatibilityData {
                    lower,
                    upper,
                    lower_t,
                    upper_t,
                    name,
                    custom_error_loc,
                }),
            ) => OpaqueTypeCustomErrorCompatibility(Box::new(
                OpaqueTypeCustomErrorCompatibilityData {
                    lower: mod_reason(lower),
                    upper: mod_reason(upper),
                    lower_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), lower_t),
                    upper_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), upper_t),
                    name,
                    custom_error_loc: f(custom_error_loc),
                },
            )),
            MappedTypeKeyCompatibility(
                deref!(MappedTypeKeyCompatibilityData {
                    source_type_loc,
                    source_type,
                    mapped_type_loc,
                    mapped_type,
                }),
            ) => MappedTypeKeyCompatibility(Box::new(MappedTypeKeyCompatibilityData {
                source_type_loc: f(source_type_loc),
                source_type: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), source_type),
                mapped_type_loc: f(mapped_type_loc),
                mapped_type: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), mapped_type),
            })),
            PropertyCompatibility(
                deref!(PropertyCompatibilityData {
                    prop,
                    lower,
                    upper,
                    lower_t,
                    upper_t,
                }),
            ) => PropertyCompatibility(Box::new(PropertyCompatibilityData {
                prop,
                lower: mod_reason(lower),
                upper: mod_reason(upper),
                lower_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), lower_t),
                upper_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), upper_t),
            })),
            ReactConfigCheck => ReactConfigCheck,
            ReactGetConfig { polarity } => ReactGetConfig { polarity },
            RecordConstructor => RecordConstructor,
            TupleElementCompatibility(
                deref!(TupleElementCompatibilityData {
                    n,
                    lower,
                    upper,
                    lower_t,
                    upper_t,
                }),
            ) => TupleElementCompatibility(Box::new(TupleElementCompatibilityData {
                n,
                lower: mod_reason(lower),
                upper: mod_reason(upper),
                lower_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), lower_t),
                upper_t: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), upper_t),
            })),
            TupleAssignment => TupleAssignment,
            TypeArgCompatibility(
                deref!(TypeArgCompatibilityData {
                    name,
                    targ,
                    lower,
                    upper,
                    polarity,
                }),
            ) => TypeArgCompatibility(Box::new(TypeArgCompatibilityData {
                name,
                polarity,
                targ: mod_reason(targ),
                lower: mod_reason(lower),
                upper: mod_reason(upper),
            })),
            TypeParamBound { name } => TypeParamBound { name },
            OpaqueTypeLowerBound { opaque_t_reason } => OpaqueTypeLowerBound {
                opaque_t_reason: mod_reason(opaque_t_reason),
            },
            OpaqueTypeUpperBound { opaque_t_reason } => OpaqueTypeUpperBound {
                opaque_t_reason: mod_reason(opaque_t_reason),
            },
            TypeGuardCompatibility => TypeGuardCompatibility,
            RendersCompatibility => RendersCompatibility,
            UnifyFlip => UnifyFlip,
            EnumRepresentationTypeCompatibility { lower, upper } => {
                EnumRepresentationTypeCompatibility {
                    lower: mod_reason(lower),
                    upper: mod_reason(upper),
                }
            }
            UnionRepresentative(
                deref!(UnionRepresentativeData {
                    loc,
                    reference_loc,
                    union,
                }),
            ) => UnionRepresentative(Box::new(UnionRepresentativeData {
                loc: f(loc),
                reference_loc: f(reference_loc),
                union: type_or_type_desc::map_loc(|l: &L| f(l.dupe()), union),
            })),
        }
    }

    let mod_loc_of_virtual_use_op_rec =
        |op: VirtualUseOp<L>| -> VirtualUseOp<M> { mod_loc_of_virtual_use_op(f, op) };

    match use_op.deref() {
        VirtualUseOpInner::Op(root) => VirtualUseOp::op(mod_loc_of_root_use_op(
            f,
            &mod_reason,
            &mod_loc_of_virtual_use_op_rec,
            root.clone(),
        )),
        VirtualUseOpInner::Frame(frame, inner_op) => VirtualUseOp::frame(
            mod_loc_of_frame_use_op(f, &mod_reason, frame.clone()),
            mod_loc_of_virtual_use_op_rec(inner_op.dupe()),
        ),
    }
}

/// Fast-path comparison for `TypeInner` pairs whose `swap_reason` would
/// only differ from `t2` in the top-level `Reason` field. For such
/// variants, comparing the non-reason fields directly via derived `Ord`
/// gives the same answer without allocating a temporary `Type`.
///
/// Returns `None` for variants whose nested data also carries reasons
/// that some `swap_reason` implementations recursively swap (`NominalT`);
/// callers handle those with their own `swap_reason`-specific recursion.
///
/// Caller must have already verified that `inner1` and `inner2` have the
/// same discriminant.
///
/// Both `reasonless_compare` (here) and
/// `flow_typing_flow_common::concrete_type_eq::eq_swap_reason` share this
/// fast path so the same set of variants benefits in either call site.
/// Profile on heavy `keyof T`/`T[K]` workloads showed ~25% of CPU spent
/// in `mod_reason_of_t` + `Rc::drop_slow` from the OCaml-style
/// `swap_reason` allocation; the OCaml original tolerates the alloc
/// because of bump-GC, but Rc heap traffic is far more expensive.
pub fn reasonless_cmp_inner_fast(
    inner1: &TypeInner,
    inner2: &TypeInner,
) -> Option<std::cmp::Ordering> {
    use crate::type_::TypeInner::AnnotT;
    use crate::type_::TypeInner::AnyT;
    use crate::type_::TypeInner::DefT;
    use crate::type_::TypeInner::FunProtoT;
    use crate::type_::TypeInner::IntersectionT;
    use crate::type_::TypeInner::KeysT;
    use crate::type_::TypeInner::NullProtoT;
    use crate::type_::TypeInner::ObjProtoT;
    use crate::type_::TypeInner::OpenT;
    use crate::type_::TypeInner::TemplateLiteralT;
    use crate::type_::TypeInner::UnionT;
    match (inner1, inner2) {
        (DefT(_, d1), DefT(_, d2)) => Some(match (d1.deref(), d2.deref()) {
            (crate::type_::DefTInner::NullT(_), crate::type_::DefTInner::NullT(_))
            | (crate::type_::DefTInner::VoidT(_), crate::type_::DefTInner::VoidT(_)) => {
                std::cmp::Ordering::Equal
            }
            (crate::type_::DefTInner::MixedT(f1, _), crate::type_::DefTInner::MixedT(f2, _)) => {
                f1.cmp(f2)
            }
            (
                crate::type_::DefTInner::RendersT(r1, _),
                crate::type_::DefTInner::RendersT(r2, _),
            ) => r1.cmp(r2),
            _ => d1.cmp(d2),
        }),
        (UnionT(_, r1), UnionT(_, r2)) => Some(r1.cmp(r2)),
        (IntersectionT(_, r1), IntersectionT(_, r2)) => Some(r1.cmp(r2)),
        (OpenT(tv1), OpenT(tv2)) => Some(tv1.id().cmp(&tv2.id())),
        (AnyT(_, s1), AnyT(_, s2)) => Some(s1.cmp(s2)),
        (KeysT(_, ity1), KeysT(_, ity2)) => Some(ity1.cmp(ity2)),
        (AnnotT(_, ity1, b1), AnnotT(_, ity2, b2)) => Some(ity1.cmp(ity2).then_with(|| b1.cmp(b2))),
        (
            TemplateLiteralT {
                quasis: q1,
                types: t1,
                ..
            },
            TemplateLiteralT {
                quasis: q2,
                types: t2,
                ..
            },
        ) => Some(q1.cmp(q2).then_with(|| t1.cmp(t2))),
        (FunProtoT(_), FunProtoT(_))
        | (NullProtoT(_), NullProtoT(_))
        | (ObjProtoT(_), ObjProtoT(_)) => Some(std::cmp::Ordering::Equal),
        _ => None,
    }
}

// type comparison mod reason
fn reasonless_compare(t1: &Type, t2: &Type) -> std::cmp::Ordering {
    if std::ptr::eq(t1.deref(), t2.deref()) {
        return std::cmp::Ordering::Equal;
    }

    // Different discriminants? Reasons are irrelevant; the discriminant order
    // (per the derived `Ord` on `TypeInner`) determines the result, with no
    // allocation needed.
    let inner1 = t1.deref();
    let inner2 = t2.deref();
    if std::mem::discriminant(inner1) != std::mem::discriminant(inner2) {
        return inner1.cmp(inner2);
    }

    // Same discriminant: shared fast paths via `reasonless_cmp_inner_fast`
    // for variants where ignoring the top-level reason gives the same
    // `Ordering` without allocating a temporary `Type`.
    if let Some(ord) = reasonless_cmp_inner_fast(inner1, inner2) {
        return ord;
    }

    // The local `swap_reason` below treats `NominalT` as opaque (top-level
    // reason swap), so derived `Ord` on `NominalType` gives the right answer
    // for that case without allocating either.
    if let (
        TypeInner::NominalT {
            nominal_type: n1, ..
        },
        TypeInner::NominalT {
            nominal_type: n2, ..
        },
    ) = (inner1, inner2)
    {
        return n1.cmp(n2);
    }

    // Fallback (rare): mirrors the OCaml local `swap_reason` for variants
    // whose nested data carries reasons we'd otherwise have to walk by hand.
    fn swap_reason(t2: &Type, t1: &Type) -> Type {
        mod_reason_of_t(&|_| reason_of_t(t1).dupe(), t2)
    }

    let swapped = swap_reason(t2, t1);
    t1.cmp(&swapped)
}

fn reasonless_eq(t1: &Type, t2: &Type) -> bool {
    reasonless_compare(t1, t2) == std::cmp::Ordering::Equal
}

// type exemplar set - reasons are not considered in compare
pub mod type_ex_set {
    use std::collections::BTreeSet;

    use super::*;

    #[derive(Clone)]
    pub struct TypeEx(pub Type);

    impl PartialEq for TypeEx {
        fn eq(&self, other: &Self) -> bool {
            reasonless_eq(&self.0, &other.0)
        }
    }

    impl Eq for TypeEx {}

    impl PartialOrd for TypeEx {
        fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(other))
        }
    }

    impl Ord for TypeEx {
        fn cmp(&self, other: &Self) -> std::cmp::Ordering {
            reasonless_compare(&self.0, &other.0)
        }
    }

    pub type TypeExSet = BTreeSet<TypeEx>;

    pub fn empty() -> TypeExSet {
        BTreeSet::new()
    }

    pub fn singleton(t: Type) -> TypeExSet {
        let mut set = BTreeSet::new();
        set.insert(TypeEx(t));
        set
    }

    pub fn mem(t: &Type, set: &TypeExSet) -> bool {
        set.contains(&TypeEx(t.dupe()))
    }

    pub fn add(t: Type, set: &mut TypeExSet) {
        set.insert(TypeEx(t));
    }
}

pub fn nominal_id_have_same_logical_module(
    file_options: &flow_common::files::FileOptions,
    _projects_options: &flow_common::flow_projects::ProjectsOptions,
    (a_id, a_name): (&ALocId, Option<&str>),
    (b_id, b_name): (&ALocId, Option<&str>),
) -> bool {
    use flow_common::files;
    use flow_parser::file_key::FileKey;
    use flow_parser::file_key::FileKeyInner;

    let haste_name_opt = |file: &FileKey| files::haste_name_opt(file_options, file);

    let matching_platform_specific_impl_and_interface_file_key =
        |a_src: &FileKey, b_src: &FileKey| -> bool {
            // A.js.flow, A.ios.js in the same directory
            files::has_declaration_ext(a_src)
                && files::chop_declaration_ext(a_src)
                    == files::chop_platform_suffix_for_file(file_options, b_src)
                || {
                    // Regardless of which namespace the Haste module has or what platform they have, if they have
                    // the same name, we assume it's the same logical module. It's impossible to happen in normal
                    // circumstances due to uniqueness guarantee. It's only possible to happen during multiplatform
                    // conformance check, but in this case we already enforced uniqueness guarantee elsewhere.
                    a_src != b_src
                        && match (haste_name_opt(a_src), haste_name_opt(b_src)) {
                            (Some(n1), Some(n2)) => {
                                let a_file =
                                    FileKey::new(FileKeyInner::SourceFile(format!("{}.js", n1)));
                                let b_file =
                                    FileKey::new(FileKeyInner::SourceFile(format!("{}.js", n2)));
                                files::chop_platform_suffix_for_file(file_options, &a_file)
                                    == files::chop_platform_suffix_for_file(file_options, &b_file)
                            }
                            _ => false,
                        }
                }
        };

    match (a_name, b_name, a_id.0.source(), b_id.0.source()) {
        (Some(a_name), Some(b_name), Some(a_src), Some(b_src)) => {
            a_name == b_name
                && (matching_platform_specific_impl_and_interface_file_key(a_src, b_src)
                    || matching_platform_specific_impl_and_interface_file_key(b_src, a_src))
        }
        _ => false,
    }
}

pub fn is_falsy(t: &Type) -> bool {
    use crate::type_::DefTInner as D;
    use crate::type_::EnumInfoInner;
    match t.deref() {
        TypeInner::DefT(_, def_t) => match &**def_t {
            D::NullT(_) | D::VoidT(_) | D::TsVoidT => true,
            D::SingletonBoolT { value: false, .. } => true,
            D::EnumValueT(info) => match info.deref().deref() {
                EnumInfoInner::ConcreteEnum(concrete) => match concrete.representation_t.deref() {
                    TypeInner::DefT(_, inner_def_t) => {
                        matches!(&**inner_def_t, D::SingletonBoolT { value: false, .. })
                    }
                    _ => false,
                },
                EnumInfoInner::AbstractEnum { representation_t } => {
                    match representation_t.deref() {
                        TypeInner::DefT(_, inner_def_t) => {
                            matches!(&**inner_def_t, D::SingletonBoolT { value: false, .. })
                        }
                        _ => false,
                    }
                }
            },
            D::SingletonStrT { value, .. } => value.as_str() == "",
            D::SingletonNumT { value, .. } => value.0 == 0.0,
            _ => false,
        },
        _ => false,
    }
}

// We use this predicate below to defensively prevent some shortcuts taken when
// we might not have enough information about the type in the LHS.
pub fn is_concrete(t: &Type) -> bool {
    match t.deref() {
        TypeInner::OpenT(_)
        | TypeInner::EvalT { .. }
        | TypeInner::TypeAppT(deref!(TypeAppTData { .. }))
        | TypeInner::KeysT(_, _)
        | TypeInner::IntersectionT(_, _)
        | TypeInner::UnionT(_, _)
        | TypeInner::NominalT { .. } => false,
        _ => true,
    }
}

pub fn is_mixed_subtype(l: &Type, mixed_flavor: MixedFlavor) -> bool {
    use MixedFlavor::*;

    use crate::type_::DefTInner as D;

    // Helper to check if DefT matches a pattern
    fn is_def_t_match<F>(t: &Type, f: F) -> bool
    where
        F: FnOnce(&D) -> bool,
    {
        match t.deref() {
            TypeInner::DefT(_, def_t) => f(def_t),
            _ => false,
        }
    }

    match l.deref() {
        TypeInner::DefT(_, def_t) if matches!(&**def_t, D::MixedT(flavor, _) if *flavor == mixed_flavor) => {
            true
        }
        TypeInner::DefT(_, def_t)
            if matches!(&**def_t, D::NullT(_))
                && matches!(mixed_flavor, MixedNonMaybe | MixedNonNull) =>
        {
            false
        }
        TypeInner::DefT(_, def_t)
            if matches!(&**def_t, D::VoidT(_) | D::TsVoidT)
                && matches!(mixed_flavor, MixedNonMaybe | MixedNonVoid) =>
        {
            false
        }
        _ if matches!(mixed_flavor, MixedNonMaybe | MixedNonNull | MixedNonVoid) => is_concrete(l),
        TypeInner::DefT(_, def_t)
            if matches!(&**def_t, D::FunT(_, _)) && matches!(mixed_flavor, MixedFunction) =>
        {
            true
        }
        TypeInner::DefT(_, def_t)
            if matches!(&**def_t, D::PolyT(_)) && matches!(mixed_flavor, MixedFunction) =>
        {
            if let D::PolyT(poly_t_data) = &**def_t {
                let t_out = &poly_t_data.t_out;
                is_def_t_match(t_out, |inner| matches!(inner, D::FunT(_, _)))
            } else {
                false
            }
        }
        _ if matches!(mixed_flavor, MixedFunction) => false,
        _ if matches!(mixed_flavor, MixedTruthy) => is_concrete(l) && !is_falsy(l),
        _ if matches!(mixed_flavor, MixedEverything) => true,
        _ => false,
    }
}

fn ground_subtype<F>(on_singleton_eq: &mut F, l: &Type, u: &Type) -> bool
where
    F: FnMut(&Type),
{
    use crate::type_::DefTInner as D;
    use crate::type_::Literal;

    match (l.deref(), u.deref()) {
        (TypeInner::OpenT(_) | TypeInner::PlaceholderT(_), _)
        | (_, TypeInner::OpenT(_) | TypeInner::PlaceholderT(_))
        | (TypeInner::UnionT(_, _), _) => false,

        (TypeInner::DefT(_, l_def), TypeInner::DefT(_, u_def))
            if matches!(&**l_def, D::NumGeneralT(_) | D::SingletonNumT { .. })
                && matches!(&**u_def, D::NumGeneralT(_)) =>
        {
            true
        }

        (TypeInner::DefT(_, l_def), TypeInner::DefT(_, u_def))
            if matches!(&**l_def, D::StrGeneralT(_) | D::SingletonStrT { .. })
                && matches!(&**u_def, D::StrGeneralT(_)) =>
        {
            true
        }

        (TypeInner::DefT(_, l_def), TypeInner::DefT(_, u_def))
            if matches!(&**l_def, D::BoolGeneralT | D::SingletonBoolT { .. })
                && matches!(&**u_def, D::BoolGeneralT) =>
        {
            true
        }

        (TypeInner::DefT(_, l_def), TypeInner::DefT(_, u_def))
            if matches!(&**l_def, D::BigIntGeneralT(_) | D::SingletonBigIntT { .. })
                && matches!(&**u_def, D::BigIntGeneralT(_)) =>
        {
            true
        }

        (TypeInner::DefT(_, l_def), TypeInner::DefT(_, u_def))
            if matches!(
                (&**l_def, &**u_def),
                (D::SymbolT | D::UniqueSymbolT(_), D::SymbolT)
            ) =>
        {
            true
        }
        (TypeInner::DefT(_, l_def), TypeInner::DefT(_, u_def))
            if matches!((&**l_def, &**u_def), (D::NullT(_), D::NullT(_))) =>
        {
            true
        }
        (TypeInner::DefT(_, l_def), TypeInner::DefT(_, u_def))
            if matches!(
                (&**l_def, &**u_def),
                (D::VoidT(_), D::VoidT(_)) | (D::VoidT(_) | D::TsVoidT, D::TsVoidT)
            ) =>
        {
            true
        }

        (TypeInner::DefT(_, l_def), TypeInner::DefT(_, u_def)) => match (&**l_def, &**u_def) {
            (
                D::SingletonStrT { value: actual, .. },
                D::SingletonStrT {
                    value: expected, ..
                },
            ) => {
                let result = expected == actual;
                if result {
                    on_singleton_eq(l);
                }
                result
            }
            (
                D::SingletonNumT { value: actual, .. },
                D::SingletonNumT {
                    value: expected, ..
                },
            ) => {
                let result = expected.0 == actual.0;
                if result {
                    on_singleton_eq(l);
                }
                result
            }
            (
                D::SingletonBoolT { value: actual, .. },
                D::SingletonBoolT {
                    value: expected, ..
                },
            ) => {
                let result = expected == actual;
                if result {
                    on_singleton_eq(l);
                }
                result
            }
            (
                D::SingletonBigIntT { value: actual, .. },
                D::SingletonBigIntT {
                    value: expected, ..
                },
            ) => {
                let result = expected.0 == actual.0;
                if result {
                    on_singleton_eq(l);
                }
                result
            }
            (D::NumericStrKeyT(_), D::NumGeneralT(_) | D::StrGeneralT(_)) => true,
            (
                D::NumericStrKeyT(actual),
                D::SingletonNumT {
                    value: expected, ..
                },
            ) => actual.0 == expected.0,
            (
                D::NumericStrKeyT(actual),
                D::SingletonStrT {
                    value: expected, ..
                },
            ) => actual.1.as_str() == expected.as_str(),
            (D::UniqueSymbolT(data1), D::UniqueSymbolT(data2)) => data1.symbol == data2.symbol,
            (_, D::MixedT(mixed_flavor, _)) => is_mixed_subtype(l, mixed_flavor.clone()),
            _ => false,
        },

        (TypeInner::TemplateLiteralT { quasis, .. }, TypeInner::DefT(_, u_def))
            if matches!(&**u_def, D::StrGeneralT(Literal::Truthy))
                && quasis.iter().any(|q| !q.is_empty()) =>
        {
            true
        }
        (TypeInner::TemplateLiteralT { .. }, TypeInner::DefT(_, u_def))
            if matches!(&**u_def, D::StrGeneralT(Literal::AnyLiteral)) =>
        {
            true
        }

        // SingletonStrT <: `${prefix}${string}`
        (TypeInner::DefT(_, l_def), TypeInner::TemplateLiteralT { quasis, types, .. })
            if matches!(&**l_def, D::SingletonStrT { .. })
                && quasis.len() == 2
                && quasis[1].is_empty()
                && types.len() == 1
                && matches!(types[0].deref(), TypeInner::DefT(_, d) if matches!(&**d, D::StrGeneralT(_)))
                && matches!(&**l_def, D::SingletonStrT { value, .. } if value.as_str().starts_with(quasis[0].as_str())) =>
        {
            on_singleton_eq(l);
            true
        }
        // SingletonStrT <: `${string}${suffix}`
        (TypeInner::DefT(_, l_def), TypeInner::TemplateLiteralT { quasis, types, .. })
            if matches!(&**l_def, D::SingletonStrT { .. })
                && quasis.len() == 2
                && quasis[0].is_empty()
                && types.len() == 1
                && matches!(types[0].deref(), TypeInner::DefT(_, d) if matches!(&**d, D::StrGeneralT(_)))
                && matches!(&**l_def, D::SingletonStrT { value, .. } if value.as_str().ends_with(quasis[1].as_str())) =>
        {
            on_singleton_eq(l);
            true
        }
        // Prefix-extends-prefix: `${p1}${string}` <: `${p2}${string}` when p1 starts with p2
        (
            TypeInner::TemplateLiteralT {
                quasis: l_quasis, ..
            },
            TypeInner::TemplateLiteralT {
                quasis: u_quasis,
                types: u_types,
                ..
            },
        ) if l_quasis.len() == 2
            && l_quasis[1].is_empty()
            && u_quasis.len() == 2
            && u_quasis[1].is_empty()
            && u_types.len() == 1
            && matches!(u_types[0].deref(), TypeInner::DefT(_, d) if matches!(&**d, D::StrGeneralT(_)))
            && l_quasis[0].as_str().starts_with(u_quasis[0].as_str()) =>
        {
            on_singleton_eq(l);
            true
        }
        // Suffix-extends-suffix mirror
        (
            TypeInner::TemplateLiteralT {
                quasis: l_quasis, ..
            },
            TypeInner::TemplateLiteralT {
                quasis: u_quasis,
                types: u_types,
                ..
            },
        ) if l_quasis.len() == 2
            && l_quasis[0].is_empty()
            && u_quasis.len() == 2
            && u_quasis[0].is_empty()
            && u_types.len() == 1
            && matches!(u_types[0].deref(), TypeInner::DefT(_, d) if matches!(&**d, D::StrGeneralT(_)))
            && l_quasis[1].as_str().ends_with(u_quasis[1].as_str()) =>
        {
            on_singleton_eq(l);
            true
        }

        (_, TypeInner::DefT(_, u_def)) if matches!(&**u_def, D::MixedT(..)) => {
            if let D::MixedT(mixed_flavor, _) = &**u_def {
                is_mixed_subtype(l, mixed_flavor.clone())
            } else {
                false
            }
        }

        (TypeInner::AnyT(_, _), _) | (_, TypeInner::AnyT(_, _)) => false,
        (TypeInner::ObjProtoT(_), TypeInner::ObjProtoT(_))
        | (TypeInner::FunProtoT(_), TypeInner::FunProtoT(_))
        | (TypeInner::FunProtoT(_), TypeInner::ObjProtoT(_)) => true,
        (TypeInner::DefT(_, l_def), TypeInner::ObjProtoT(_)) => {
            if let D::ObjT(obj) = l_def.deref() {
                matches!(
                    obj.proto_t.deref(),
                    TypeInner::ObjProtoT(_) | TypeInner::FunProtoT(_)
                )
            } else {
                false
            }
        }
        (TypeInner::DefT(_, l_def), TypeInner::FunProtoT(_)) => {
            if let D::ObjT(obj) = l_def.deref() {
                matches!(obj.proto_t.deref(), TypeInner::FunProtoT(_))
            } else {
                false
            }
        }
        _ => false,
    }
}

pub fn ground_subtype_use_t<F, CX: ContextFamily>(
    on_singleton_eq: &mut F,
    l: &Type,
    u: &UseT<CX>,
) -> bool
where
    F: FnMut(&Type),
{
    match u.deref() {
        UseTInner::UseT(_, t) => ground_subtype(on_singleton_eq, l, t),
        _ => false,
    }
}

pub fn quick_subtype<F>(on_singleton_eq: Option<&mut F>, t1: &Type, t2: &Type) -> bool
where
    F: FnMut(&Type),
{
    use crate::type_::DefTInner as D;

    let check_ground = match on_singleton_eq {
        Some(f) => ground_subtype(f, t1, t2),
        None => ground_subtype(&mut |_: &Type| {}, t1, t2),
    };

    if check_ground {
        return true;
    }
    match (t1.deref(), t2.deref()) {
        (TypeInner::DefT(_, def1), _) if matches!(&**def1, D::EmptyT) => true,
        (TypeInner::DefT(_, def1), TypeInner::DefT(_, def2))
            if matches!(&**def1, D::StrGeneralT(_))
                && matches!(&**def2, D::SingletonStrT { .. }) =>
        {
            false
        }
        (TypeInner::DefT(_, def1), TypeInner::DefT(_, def2))
            if matches!(&**def1, D::NumGeneralT(_))
                && matches!(&**def2, D::SingletonNumT { .. }) =>
        {
            false
        }
        (TypeInner::DefT(_, def1), TypeInner::DefT(_, def2))
            if matches!(&**def1, D::BigIntGeneralT(_))
                && matches!(&**def2, D::SingletonBigIntT { .. }) =>
        {
            false
        }
        (TypeInner::DefT(_, def1), TypeInner::DefT(_, def2))
            if matches!(&**def1, D::BoolGeneralT)
                && matches!(&**def2, D::SingletonBoolT { .. }) =>
        {
            false
        }
        _ => reasonless_eq(t1, t2),
    }
}

pub fn reason_of_propref(propref: &crate::type_::PropRef) -> &Reason {
    use crate::type_::PropRef;
    match propref {
        PropRef::Named { reason, .. } | PropRef::Constructor(reason) => reason,
        PropRef::Computed(t) => reason_of_t(t),
    }
}

pub fn mk_named_prop(
    reason: Reason,
    from_indexed_access: bool,
    name: flow_common::reason::Name,
) -> crate::type_::PropRef {
    crate::type_::PropRef::Named {
        reason,
        name,
        from_indexed_access,
    }
}

/// The values held by a slot (a parameter, property or tuple element) declared with type `t`: an
/// optional slot holds `undefined` when it is left out. Its values are the union of `void` and `t`
/// that [optional_slot_type] recognizes, and a value flows into it as into the slot.
pub fn slot_value_t(t: &Type, optional: bool) -> Type {
    if !optional {
        return t.dupe();
    }
    let reason = reason_of_t(t);
    Type::new(TypeInner::UnionT(
        reason.dupe(),
        crate::type_::union_rep::make(
            None,
            crate::type_::union_rep::UnionKind::OptionalKind,
            crate::type_::void::why(reason.dupe()),
            t.dupe(),
            Rc::from([]),
        ),
    ))
}

/// The use that checks a value flowing into a slot declared with type `t`: an optional slot also
/// accepts `undefined`.
pub fn slot_use_t<CX: ContextFamily>(use_op: UseOp, t: Type, optional: bool) -> UseT<CX> {
    UseT::new(UseTInner::UseT(use_op, slot_value_t(&t, optional)))
}

/// The declared type of the optional slot that `t`, a union of `void` and that type built by
/// [slot_value_t], takes the values of.
pub fn optional_slot_type(t: &Type) -> Option<Type> {
    use crate::type_::union_rep::UnionKind;

    let TypeInner::UnionT(_, rep) = t.deref() else {
        return None;
    };
    if rep.union_kind() != UnionKind::OptionalKind {
        return None;
    }
    rep.members_iter().nth(1).map(|t| t.dupe())
}

/// `?t`: the union of `t`, `null` and `void`. Its `null` and `void` stand for the whole `?t`, at
/// `reason`. `source_aloc` is the location of the `?t` annotation, if there is one.
pub fn maybe_t(source_aloc: Option<ALocId>, reason: Reason, t: Type) -> Type {
    use crate::type_::null;
    use crate::type_::union_rep;
    use crate::type_::void;

    let null_or_void = reason.dupe().replace_desc(None);
    Type::new(TypeInner::UnionT(
        reason,
        union_rep::make(
            source_aloc,
            union_rep::UnionKind::UnknownKind,
            t,
            null::make_with_source(null_or_void.dupe(), crate::type_::NullSource::Maybe),
            Rc::from([void::make_with_source(
                null_or_void,
                crate::type_::VoidSource::Maybe,
            )]),
        ),
    ))
}

pub fn maybe(t: Type) -> Type {
    let reason = reason_of_t(&t).dupe();
    maybe_t(None, reason, t)
}

fn is_null_or_void(t: &Type) -> bool {
    use crate::type_::DefTInner;

    matches!(t.deref(), TypeInner::DefT(_, d) if matches!(**d, DefTInner::NullT(_) | DefTInner::VoidT(_)))
}

/// Whether `t` is a union with `null` and `void` members and others, as `?T` is (`maybe_t`).
pub fn is_maybe_union(t: &Type) -> bool {
    use crate::type_::DefTInner;

    let TypeInner::UnionT(_, rep) = t.deref() else {
        return false;
    };
    let (mut null, mut void, mut other) = (false, false, false);
    for m in rep.members_iter() {
        match m.deref() {
            TypeInner::DefT(_, d) if matches!(**d, DefTInner::NullT(_)) => null = true,
            TypeInner::DefT(_, d) if matches!(**d, DefTInner::VoidT(_)) => void = true,
            _ => other = true,
        }
    }
    null && void && other
}

/// `T` when `t` is `?T` (`maybe_t`): a union of `T`, `null` and `void`.
pub fn maybe_inner(t: &Type) -> Option<Type> {
    if !is_maybe_union(t) {
        return None;
    }
    let TypeInner::UnionT(_, rep) = t.deref() else {
        return None;
    };
    let mut rest = rep.members_iter().filter(|t| !is_null_or_void(t));
    match (rest.next(), rest.next()) {
        (Some(t), None) => Some(t.dupe()),
        _ => None,
    }
}

/// The members of `t` other than `null` and `void`, when `t` is a union with `null` and `void`
/// members, as `?T` is (`maybe_t`). A value fits `t` when the rest of it, without its own `null`
/// and `void`, fits these members.
pub fn non_maybe_members(t: &Type) -> Option<Type> {
    if !is_maybe_union(t) {
        return None;
    }
    let TypeInner::UnionT(reason, rep) = t.deref() else {
        return None;
    };
    let rest: Vec<Type> = rep
        .members_iter()
        .filter(|t| !is_null_or_void(t))
        .map(|t| t.dupe())
        .collect();
    Some(union_of_ts(reason.dupe(), rest, None))
}

pub fn make_exact_object(
    reason_obj: Reason,
    obj: Rc<crate::type_::ObjType>,
    reason_op: &Reason,
) -> Type {
    use flow_common::reason::VirtualReasonDesc::RTypeAlias;

    use crate::type_::DefT;
    use crate::type_::DefTInner;
    use crate::type_::Flags;
    use crate::type_::ObjKind;
    use crate::type_::ObjType;

    let obj_kind = match obj.flags.obj_kind {
        ObjKind::Inexact => ObjKind::Exact,
        ref k => k.clone(),
    };

    // This case analysis aims at recovering a potential type alias associated
    // with an $Exact<> constructor.
    let reason_obj = match reason_op.desc(false) {
        Some(RTypeAlias(deref!((n, loc, _)))) => {
            let n = n.dupe();
            let loc = loc.dupe();
            reason_obj.update_desc(|desc| match &desc {
                Some(RTypeAlias(deref!((_, _, inner_desc)))) => {
                    Some(flow_common::reason::VirtualReasonDesc::RTypeAlias(
                        Arc::new((n.dupe(), loc.dupe(), inner_desc.dupe())),
                    ))
                }
                _ => Some(flow_common::reason::VirtualReasonDesc::RTypeAlias(
                    Arc::new((n.dupe(), loc.dupe(), desc.map(Arc::new))),
                )),
            })
        }
        _ => {
            // If r is an RTypeAlias, then this alias is no longer valid.
            reason_obj.update_desc(|desc| {
                desc.map(flow_common::reason::VirtualReasonDesc::invalidate_rtype_alias)
            })
        }
    };

    Type::new(TypeInner::DefT(
        reason_obj,
        DefT::new(DefTInner::ObjT(Rc::new(ObjType {
            flags: Flags {
                obj_kind,
                react_dro: obj.flags.react_dro.clone(),
            },
            props_tmap: obj.props_tmap.dupe(),
            proto_t: obj.proto_t.dupe(),
            call_t: obj.call_t,
            reachable_targs: obj.reachable_targs.dupe(),
            strictness_kind: obj.strictness_kind,
            literal: obj.literal,
        }))),
    ))
}

pub fn statics(t: &Type) -> Option<&Type> {
    use crate::type_::DefTInner;

    match t.deref() {
        TypeInner::DefT(_, def) => match def.deref() {
            DefTInner::FunT(statics, _) => Some(statics),
            DefTInner::ClassT(t) => statics(t),
            DefTInner::PolyT(poly) => statics(&poly.t_out),
            DefTInner::InstanceT(instance) => Some(&instance.static_),
            _ => None,
        },
        TypeInner::ThisInstanceT(instance) => Some(&instance.instance.static_),
        _ => None,
    }
}

pub fn class_type(t: Type, annot_loc: Option<ALoc>) -> Type {
    use crate::type_::DefT;
    use crate::type_::DefTInner;

    let reason = reason_of_t(&t).dupe();
    let reason = match annot_loc {
        Some(loc) => reason.reposition_and_annotate(loc),
        None => reason,
    };
    Type::new(TypeInner::DefT(reason, DefT::new(DefTInner::ClassT(t))))
}

/// The use that adds the concrete types of what flows into it to `collector`.
pub fn collect_lower_bounds_use_t<CX: ContextFamily>(
    reason: Reason,
    collector: TypeCollector,
) -> UseT<CX> {
    UseT::new(UseTInner::ConcretizeT(Box::new(ConcretizeTData {
        reason,
        kind: ConcretizationKind::ConcretizeForLowerBounds,
        seen: ConcretizeSeen::new(),
        collector,
    })))
}

pub fn extends_use_type<CX: ContextFamily>(use_op: UseOp, l: Type, u: Type) -> UseT<CX> {
    let reason = reason_of_t(&u).dupe().update_desc_new(|desc| desc);
    UseT::new(UseTInner::ExtendsUseT(Box::new(ExtendsUseTData {
        use_op,
        reason,
        targs: Vec::new().into(),
        chain: crate::type_::Chain::new(),
        true_t: l,
        false_t: u,
    })))
}

pub fn poly_type(
    id: crate::type_::poly::Id,
    tparams_loc: ALoc,
    tparams: vec1::Vec1<crate::type_::TypeParam>,
    t: Type,
    strictness_kind: crate::type_::TypeStrictnessKind,
    poly_kind: PolyTKind,
) -> Type {
    use crate::type_::DefT;
    use crate::type_::DefTInner;

    let reason = reason_of_t(&t).dupe();
    let annot_loc = reason.loc().dupe();
    let reason = reason.annotate(annot_loc);
    Type::new(TypeInner::DefT(
        reason,
        DefT::new(DefTInner::PolyT(Box::new(PolyTData {
            kind: poly_kind,
            tparams_loc,
            tparams: tparams.into_vec().into(),
            t_out: t,
            id,
            strictness_kind,
        }))),
    ))
}

pub fn poly_type_of_tparam_list(
    id: crate::type_::poly::Id,
    tparams_loc: ALoc,
    tparams: Rc<[crate::type_::TypeParam]>,
    t: Type,
    strictness_kind: crate::type_::TypeStrictnessKind,
    poly_kind: PolyTKind,
) -> Type {
    match vec1::Vec1::try_from_vec(tparams.to_vec()) {
        Err(_) => t,
        Ok(tparams_nel) => poly_type(id, tparams_loc, tparams_nel, t, strictness_kind, poly_kind),
    }
}

pub fn poly_type_of_tparams(
    id: crate::type_::poly::Id,
    tparams: crate::type_::TypeParams,
    t: Type,
    strictness_kind: crate::type_::TypeStrictnessKind,
    poly_kind: PolyTKind,
) -> Type {
    match tparams {
        None => t,
        Some((tparams_loc, tparams_nel)) => {
            poly_type(id, tparams_loc, tparams_nel, t, strictness_kind, poly_kind)
        }
    }
}

pub fn typeapp_with_use_op(
    from_value: bool,
    use_desc: bool,
    reason: Reason,
    use_op: UseOp,
    t: Type,
    targs: Vec<Type>,
    strictness_kind: TypeStrictnessKind,
) -> Type {
    let reason = reason.replace_desc(desc_of_t(&t).cloned());
    Type::new(TypeInner::TypeAppT(Box::new(TypeAppTData {
        reason,
        use_op,
        type_: t,
        targs: targs.into(),
        from_value,
        use_desc,
        strictness_kind,
    })))
}

pub fn typeapp(
    from_value: bool,
    use_desc: bool,
    reason: Reason,
    t: Type,
    targs: Vec<Type>,
    strictness_kind: TypeStrictnessKind,
) -> Type {
    let use_op = UseOp::op(RootUseOp::TypeApplication {
        type_: TypeApplicationTarget::Reason(reason.dupe()),
    });
    typeapp_with_use_op(
        from_value,
        use_desc,
        reason,
        use_op,
        t,
        targs,
        strictness_kind,
    )
}

pub fn typeapp_annot(
    from_value: bool,
    use_desc: bool,
    loc: ALoc,
    t: Type,
    targs: Vec<Type>,
    strictness_kind: TypeStrictnessKind,
) -> Type {
    use flow_common::reason::mk_annot_reason;

    let desc = desc_of_t(&t).cloned();
    let reason = mk_annot_reason(desc, loc);
    let use_op = UseOp::op(RootUseOp::TypeApplication {
        type_: TypeApplicationTarget::Reason(reason.dupe()),
    });
    Type::new(TypeInner::TypeAppT(Box::new(TypeAppTData {
        reason,
        use_op,
        type_: t,
        targs: targs.into(),
        from_value,
        use_desc,
        strictness_kind,
    })))
}

pub fn implicit_typeapp(
    t: Type,
    targs: Vec<Type>,
    annot_loc: Option<ALoc>,
    strictness_kind: TypeStrictnessKind,
) -> Type {
    let reason = reason_of_t(&t).dupe();
    let reason = match annot_loc {
        Some(loc) => reason.reposition_and_annotate(loc),
        None => reason,
    };
    let use_op = UseOp::op(RootUseOp::TypeApplication {
        type_: TypeApplicationTarget::Reason(reason.dupe()),
    });
    Type::new(TypeInner::TypeAppT(Box::new(TypeAppTData {
        reason,
        use_op,
        type_: t,
        targs: targs.into(),
        from_value: false,
        use_desc: false,
        strictness_kind,
    })))
}

pub fn this_typeapp(
    t: Type,
    this: Type,
    targs: Option<Vec<Type>>,
    annot_loc: Option<ALoc>,
) -> Type {
    let reason = reason_of_t(&t).dupe();
    let reason = match annot_loc {
        Some(loc) => reason.reposition_and_annotate(loc),
        None => reason,
    };
    Type::new(TypeInner::ThisTypeAppT(Box::new(ThisTypeAppTData {
        reason,
        this_t: this,
        type_: t,
        targs: targs.map(|v| v.into()),
    })))
}

pub fn typeof_annotation(
    reason: Reason,
    t: Type,
    targs: Option<(FlowSmolStr, Vec<Type>, TypeStrictnessKind)>,
) -> Type {
    use flow_common::reason::mk_annot_reason;

    let annot_loc = reason.loc().dupe();
    let desc_for_tapp = reason.desc(true).cloned();
    let t_annot = Type::new(TypeInner::AnnotT(
        reason.dupe().opt_annotate(Some(annot_loc.dupe())),
        t,
        false,
    ));
    match targs {
        None => t_annot,
        Some((name, targs, strictness_kind)) => {
            let reason_tapp = mk_annot_reason(desc_for_tapp, annot_loc.dupe());
            let use_op = UseOp::op(RootUseOp::TypeApplication {
                type_: TypeApplicationTarget::Typeof(Box::new(TypeofApplicationData {
                    reason: reason_tapp,
                    name,
                })),
            });
            typeapp_with_use_op(true, false, reason, use_op, t_annot, targs, strictness_kind)
        }
    }
}

pub fn push_type_alias_reason(r: &Reason, t: Type) -> Type {
    use flow_common::reason::VirtualReasonDesc::RTypeAlias;

    match r.desc(false) {
        Some(RTypeAlias(deref!((n, _, _)))) => {
            let n = n.dupe();
            mod_reason_of_t(
                &|reason: Reason| {
                    reason.update_desc(|desc| {
                        Some(flow_common::reason::VirtualReasonDesc::RTypeAlias(
                            Arc::new((n.dupe(), None, desc.map(Arc::new))),
                        ))
                    })
                },
                &t,
            )
        }
        _ => t,
    }
}

pub fn type_t_of_annotated_or_inferred(x: &crate::type_::AnnotatedOrInferred) -> &Type {
    use crate::type_::AnnotatedOrInferred::*;
    match x {
        Inferred(t) | Hinted(t) | Annotated(t) => t,
    }
}

pub fn map_annotated_or_inferred<F>(
    f: F,
    x: crate::type_::AnnotatedOrInferred,
) -> crate::type_::AnnotatedOrInferred
where
    F: FnOnce(Type) -> Type,
{
    use crate::type_::AnnotatedOrInferred::*;
    match x {
        Inferred(t) => Inferred(f(t)),
        Hinted(t) => Hinted(f(t)),
        Annotated(t) => Annotated(f(t)),
    }
}

pub fn union_of_ts(
    reason: Reason,
    ts: Vec<Type>,
    kind: Option<crate::type_::union_rep::UnionKind>,
) -> Type {
    use crate::type_::DefT;
    use crate::type_::DefTInner;
    use crate::type_::union_rep;

    let kind = kind.unwrap_or(union_rep::UnionKind::UnknownKind);
    match ts.len() {
        0 => Type::new(TypeInner::DefT(reason, DefT::new(DefTInner::EmptyT))),
        1 => ts.into_iter().next().unwrap(),
        _ => {
            let mut iter = ts.into_iter();
            let t0 = iter.next().unwrap();
            let t1 = iter.next().unwrap();
            let rest: Vec<Type> = iter.collect();
            let rep = union_rep::make(None, kind, t0, t1, rest.into());
            Type::new(TypeInner::UnionT(reason, rep))
        }
    }
}

pub fn union_of_ts_opt(
    reason: Reason,
    ts: Vec<Type>,
    kind: Option<crate::type_::union_rep::UnionKind>,
) -> Option<Type> {
    use crate::type_::union_rep;

    let kind = kind.unwrap_or(union_rep::UnionKind::UnknownKind);
    match ts.len() {
        0 => None,
        1 => ts.into_iter().next(),
        _ => {
            let mut iter = ts.into_iter();
            let t0 = iter.next().unwrap();
            let t1 = iter.next().unwrap();
            let rest: Vec<Type> = iter.collect();
            let rep = union_rep::make(None, kind, t0, t1, rest.into());
            Some(Type::new(TypeInner::UnionT(reason, rep)))
        }
    }
}

pub fn annotated_or_inferred_of_option(
    default: Type,
    t: Option<Type>,
) -> crate::type_::AnnotatedOrInferred {
    use crate::type_::AnnotatedOrInferred::*;
    match t {
        Some(t) => Annotated(t),
        None => Inferred(default),
    }
}

/// As in TypeScript, a method of a TypeScript object type is a method signature. It checks its
/// receiver like a function does, since an object type's method has no `this` of its own.
pub fn object_type_method_signature(t: &Type) -> Type {
    use crate::type_::DefT;
    use crate::type_::DefTInner;
    use crate::type_::FunType;
    use crate::type_::PolyTData;
    use crate::type_::ThisStatus;

    match t.deref() {
        TypeInner::DefT(r, def_t) => match def_t.deref() {
            DefTInner::FunT(statics, ft) => Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::FunT(
                    statics.dupe(),
                    Rc::new(FunType {
                        this_t: (ft.this_t.0.dupe(), ThisStatus::ThisUnboundMethod),
                        ..(**ft).clone()
                    }),
                )),
            )),
            DefTInner::PolyT(poly) => Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(DefTInner::PolyT(Box::new(PolyTData {
                    t_out: object_type_method_signature(&poly.t_out),
                    ..(**poly).clone()
                }))),
            )),
            _ => t.dupe(),
        },
        _ => t.dupe(),
    }
}

/// The receiver type unification compares a function by: its `this` type, or `mixed` for a method
/// without an explicit `this`.
pub fn this_for_unification(funtype: &crate::type_::FunType) -> Type {
    use crate::type_::ThisStatus;
    use crate::type_::mixed_t;

    let (this, subtyping) = &funtype.this_t;
    match subtyping {
        ThisStatus::ThisFunction
        | ThisStatus::ThisUnboundMethod
        | ThisStatus::ThisMethodWithExplicitThis => this.dupe(),
        ThisStatus::ThisMethod => mixed_t::make(reason_of_t(this).dupe()),
    }
}

pub fn all_explicit_targs(targs: Option<&[crate::type_::Targ]>) -> Option<Vec<crate::type_::Targ>> {
    use crate::type_::Targ;

    let targs = targs?;
    let mut result = Vec::new();
    for targ in targs {
        match targ {
            Targ::ExplicitArg(_) => result.push(targ.clone()),
            Targ::ImplicitArg(_) => return None,
        }
    }
    Some(result)
}

pub fn all_explicit_targ_ts(targs: Option<&[crate::type_::Targ]>) -> Option<Vec<Type>> {
    use crate::type_::Targ;

    let targs = targs?;
    let mut result = Vec::new();
    for targ in targs {
        match targ {
            Targ::ExplicitArg(t) => result.push(t.dupe()),
            Targ::ImplicitArg(_) => return None,
        }
    }
    Some(result)
}

pub fn tuple_length(reason: Reason, inexact: bool, num_req: i32, num_total: i32) -> Type {
    use crate::type_::DefT;
    use crate::type_::DefTInner as D;
    use crate::type_::Literal;
    use crate::type_::NumberLiteral;
    use crate::type_::TypeInner;

    if inexact {
        let r = reason.replace_desc(None);
        Type::new(TypeInner::DefT(
            r,
            DefT::new(D::NumGeneralT(Literal::AnyLiteral)),
        ))
    } else {
        let ts: Vec<Type> = (num_req..=num_total)
            .map(|n: i32| {
                let r = reason.dupe().replace_desc(None);
                let float = n as f64;
                let string = n.to_string().into();
                let t = DefT::new(D::SingletonNumT {
                    from_annot: false,
                    value: NumberLiteral(float, string),
                });
                Type::new(TypeInner::DefT(r, t))
            })
            .collect();
        union_of_ts(reason, ts, None)
    }
}

pub fn tuple_ts_of_elements(elements: &[crate::type_::TupleElement]) -> Vec<Type> {
    elements
        .iter()
        .map(|elem| slot_value_t(&elem.t, elem.optional))
        .collect()
}

pub fn mk_tuple_element(
    reason: Reason,
    t: Type,
    name: Option<FlowSmolStr>,
    optional: bool,
    polarity: flow_common::polarity::Polarity,
) -> crate::type_::TupleElement {
    crate::type_::TupleElement {
        reason,
        name,
        t,
        polarity,
        optional,
    }
}

pub fn reason_of_resolved_param(param: &crate::type_::ResolvedParam) -> &Reason {
    use crate::type_::ResolvedParam::*;

    match param {
        ResolvedSpreadArg(deref!(crate::type_::ResolvedSpreadArgData(reason, _, _))) => reason,
        ResolvedAnySpreadArg(t) | ResolvedVariadicSpreadArg(t) => reason_of_t(t),
        ResolvedArg(deref!(crate::type_::ResolvedArgData(tuple_elem, _))) => &tuple_elem.reason,
    }
}

/// The type parameter `t` where it is also known to satisfy `bound`, as in TypeScript: in the
/// true branch of a conditional type that checks it. An intersection `t` gets `bound` as another
/// member, as TypeScript does when a substitution type's base is not a type variable.
pub fn narrow_tparam(t: &Type, bound: Type) -> Option<Type> {
    use crate::type_::DefTInner;
    use crate::type_::inter_rep;

    if let TypeInner::IntersectionT(reason, rep) = t.deref() {
        let members: Vec<Type> = rep
            .members_iter()
            .duped()
            .chain(std::iter::once(bound))
            .collect();
        let [t0, t1, ts @ ..] = members.as_slice() else {
            return None;
        };
        return Some(Type::new(TypeInner::IntersectionT(
            reason.dupe(),
            inter_rep::make(t0.dupe(), t1.dupe(), ts.into()),
        )));
    }
    let TypeInner::GenericT(
        deref!(GenericTData {
            reason,
            name,
            id,
            bound: declared_bound,
            no_infer,
        }),
    ) = t.deref()
    else {
        return None;
    };
    let bound = match declared_bound.deref() {
        TypeInner::DefT(_, d)
            if matches!(
                d.deref(),
                DefTInner::MixedT(MixedFlavor::MixedEverything, _)
            ) =>
        {
            bound
        }
        _ => Type::new(TypeInner::IntersectionT(
            reason_of_t(&bound).dupe(),
            inter_rep::make(declared_bound.dupe(), bound, Rc::from([])),
        )),
    };
    Some(Type::new(TypeInner::GenericT(Box::new(GenericTData {
        reason: reason.dupe(),
        name: name.dupe(),
        id: id.clone(),
        bound,
        no_infer: *no_infer,
    }))))
}

/// Extract the property name from a key type that is a SingletonStrT,
/// possibly wrapped in a GenericT. Returns None for non-string-literal keys.  
pub fn string_of_singleton_string_type(t: &Type) -> Option<&FlowSmolStr> {
    use crate::type_::DefTInner;

    match t.deref() {
        TypeInner::DefT(_, def_t) => match def_t.deref() {
            DefTInner::SingletonStrT { value: name, .. } => Some(name),
            _ => None,
        },
        TypeInner::GenericT(deref!(GenericTData { bound, .. })) => match bound.deref() {
            TypeInner::DefT(_, def_t) => match def_t.deref() {
                DefTInner::SingletonStrT { value: name, .. } => Some(name),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

pub fn dro_of_type(t: &Type) -> Option<&crate::type_::ReactDro> {
    use crate::type_::ArrType;
    use crate::type_::ArrayATData;
    use crate::type_::DefTInner;
    use crate::type_::TupleATData;

    match t.deref() {
        TypeInner::DefT(_, def_t) => match &**def_t {
            DefTInner::ObjT(obj) => obj.flags.react_dro.as_ref(),
            DefTInner::InstanceT(inst) => inst.inst.inst_react_dro.as_ref(),
            DefTInner::ArrT(arr) => match arr.as_ref() {
                ArrType::ArrayAT(deref!(ArrayATData { react_dro, .. })) => react_dro.as_ref(),
                ArrType::TupleAT(deref!(TupleATData { react_dro, .. })) => react_dro.as_ref(),
                ArrType::ROArrayAT(deref!(ROArrayATData { react_dro, .. })) => react_dro.as_ref(),
            },
            _ => None,
        },
        _ => None,
    }
}

pub fn normalize_jsx_children_prop(
    loc_children: flow_aloc::ALoc,
    jsx_children: Vec<Type>,
) -> Option<Type> {
    use flow_common::reason::mk_reason;

    use crate::type_::ArrType;
    use crate::type_::ArrayATData;
    use crate::type_::DefT;
    use crate::type_::DefTInner as D;
    use crate::type_::TupleElement;
    use crate::type_::TupleView;
    use crate::type_::TupleViewKind;
    use crate::type_::TypeInner;

    match jsx_children.len() {
        // If we have no children then React will not pass in any value for children.
        0 => None,
        // If we know that we have exactly one argument then React will pass in that single value.
        // Notable we do not wrap the type in an array as React returns the single value.
        1 => jsx_children.into_iter().next(),
        // If we have two or more known arguments then we want to create a tuple array type for our children.
        _ => {
            // Create a reason where the location is between our first and last known argument.
            let r = mk_reason(None, loc_children);
            let arity = jsx_children.len() as i32;
            let elements: Vec<TupleElement> = jsx_children
                .iter()
                .map(|t| {
                    mk_tuple_element(
                        reason_of_t(t).dupe(),
                        t.dupe(),
                        None,
                        false,
                        flow_common::polarity::Polarity::Neutral,
                    )
                })
                .collect();
            Some(Type::new(TypeInner::DefT(
                r.dupe(),
                DefT::new(D::ArrT(std::rc::Rc::new(ArrType::ArrayAT(Box::new(
                    ArrayATData {
                        elem_t: union_of_ts(r, jsx_children, None),
                        tuple_view: Some(TupleView {
                            kind: TupleViewKind::ArrayLiteral,
                            elements: elements.into(),
                            arity: (arity, arity),
                            inexact: false,
                            rest: None,
                        }),
                        react_dro: None,
                        strictness_kind: TypeStrictnessKind::Flow,
                        literal: ArrLiteral::Literal,
                        fresh: true,
                    },
                ))))),
            )))
        }
    }
}

pub fn map_property<F>(f: F, prop: crate::type_::PropertyType) -> crate::type_::PropertyType
where
    F: Fn(Type) -> Type,
{
    use crate::type_::PropertyType;

    match prop {
        PropertyType::OrdinaryField {
            type_,
            polarity,
            optional,
        } => PropertyType::OrdinaryField {
            type_: f(type_),
            polarity,
            optional,
        },
        PropertyType::SyntheticField { get_type, set_type } => PropertyType::SyntheticField {
            get_type: get_type.map(&f),
            set_type: set_type.map(&f),
        },
    }
}

pub fn mk_possibly_generic_render_type(
    variant: flow_parser::ast::types::RendersVariant,
    reason: Reason,
    t: Type,
) -> Option<Type> {
    use std::rc::Rc;

    use flow_parser::ast::types::RendersVariant;

    use crate::type_::CanonicalRendersForm;
    use crate::type_::DefT;
    use crate::type_::DefTInner as D;
    use crate::type_::RendersVariant as TypeRendersVariant;
    use crate::type_::TypeInner;

    fn singleton_or_union_of_generic_t(t: &Type) -> Option<(Type, Vec<Type>)> {
        fn loop_inner(acc: Option<Vec<Type>>, t: &Type) -> Option<Vec<Type>> {
            match (acc, &**t) {
                (None, _) => None,
                (Some(mut l), TypeInner::GenericT(..)) => {
                    l.push(t.dupe());
                    Some(l)
                }
                (acc, TypeInner::UnionT(_, rep)) => rep.members_iter().fold(acc, loop_inner),
                _ => None,
            }
        }
        match loop_inner(Some(Vec::new()), t) {
            None => None,
            Some(v) if v.is_empty() => None,
            Some(mut v) => {
                let hd = v.remove(0);
                Some((hd, v))
            }
        }
    }

    if !matches!(variant, RendersVariant::Star) {
        if let Some((hd, tl)) = singleton_or_union_of_generic_t(&t) {
            let result_t = match variant {
                RendersVariant::Normal => t,
                RendersVariant::Maybe => {
                    let mut types: Vec<Type> = std::iter::once(hd).chain(tl).collect();
                    types.push(Type::new(TypeInner::DefT(
                        reason.dupe(),
                        DefT::new(D::NullT(crate::type_::NullSource::Normal)),
                    )));
                    types.push(Type::new(TypeInner::DefT(
                        reason.dupe(),
                        DefT::new(D::VoidT(crate::type_::VoidSource::Normal)),
                    )));
                    types.push(Type::new(TypeInner::DefT(
                        reason.dupe(),
                        DefT::new(D::SingletonBoolT {
                            value: false,
                            from_annot: true,
                        }),
                    )));
                    union_of_ts(reason.dupe(), types, None)
                }
                RendersVariant::Star => unreachable!("Already banned above"),
            };
            Some(Type::new(TypeInner::DefT(
                reason,
                DefT::new(D::RendersT(
                    Rc::new(CanonicalRendersForm::StructuralRenders {
                        renders_variant: TypeRendersVariant::RendersNormal,
                        renders_structural_type: result_t,
                    }),
                    None,
                )),
            )))
        } else {
            None
        }
    } else {
        None
    }
}

// Construct signatures don't have a meaningful `this`, and the class
// `constructor` we sometimes use as a synthetic construct signature has the
// class-instance type as its return. This helper walks the funtype leaves of
// [t] (plain [FunT], a [PolyT] whose [t_out] is a [FunT], or [IntersectionT] of either)
// and rewrites each leaf's [this_t] to an unconstrained any, optionally also
// overriding [return_t]. Each leaf keeps its [ThisStatus]: as in TypeScript, a
// class `constructor` is a method signature and a construct signature is not.
//
// Used by the construct-signature plumbing in [type_annotation.rs] and [flow_js/].
pub fn normalize_construct_sig(override_return_t: Option<Type>, t: Type) -> Type {
    use crate::type_::AnySource;
    use crate::type_::DefT;
    use crate::type_::DefTInner;
    use crate::type_::PolyTData;
    use crate::type_::ThisStatus;
    use crate::type_::any_t;

    fn rewrite_fun(
        ft: &crate::type_::FunType,
        override_return_t: &Option<Type>,
    ) -> crate::type_::FunType {
        let (this_t, this_status): &(Type, ThisStatus) = &ft.this_t;
        let any_this_t = any_t::make(AnySource::AnyError(None), reason_of_t(this_t).dupe());
        let return_t = override_return_t
            .as_ref()
            .map(|t| t.dupe())
            .unwrap_or_else(|| ft.return_t.dupe());
        crate::type_::FunType {
            this_t: (any_this_t, this_status.clone()),
            return_t,
            ..ft.clone()
        }
    }
    fn go(t: Type, override_return_t: &Option<Type>) -> Type {
        match &*t {
            TypeInner::DefT(r, def_t) => match &**def_t {
                DefTInner::FunT(statics, ft) => Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::FunT(
                        statics.dupe(),
                        Rc::new(rewrite_fun(ft, override_return_t)),
                    )),
                )),
                // Reuse the original Poly id. Every consumer normalizes on read, so the
                // instantiation cache only ever holds entries computed from the
                // normalized body; reusing the id lets repeated reads share those
                // entries. Regenerating it would be correct but defeat the cache.
                DefTInner::PolyT(
                    deref!(PolyTData {
                        kind: poly_kind,
                        tparams_loc,
                        tparams,
                        t_out,
                        id,
                        strictness_kind,
                    }),
                ) => Type::new(TypeInner::DefT(
                    r.dupe(),
                    DefT::new(DefTInner::PolyT(Box::new(PolyTData {
                        kind: *poly_kind,
                        tparams_loc: tparams_loc.dupe(),
                        tparams: tparams.dupe(),
                        t_out: go(t_out.dupe(), override_return_t),
                        id: id.dupe(),
                        strictness_kind: *strictness_kind,
                    }))),
                )),
                _ => t.dupe(),
            },
            TypeInner::IntersectionT(r, rep) => Type::new(TypeInner::IntersectionT(
                r.dupe(),
                rep.map(|t| go(t.dupe(), override_return_t)),
            )),
            _ => t.dupe(),
        }
    }
    go(t, &override_return_t)
}

/// Whether `t` is the config of a component, which the config of a component with only a rest
/// parameter of that type leaves as it is.
pub fn is_component_config(t: &Type) -> bool {
    matches!(t.deref(), TypeInner::EvalT { defer_use_t, .. }
        if matches!(defer_use_t.2.deref(), Destructor::ReactCheckComponentConfig { .. }))
}

/// Reason-description-free identity for constant-folding loop guards (`ResolveUnionT`,
/// `ResolveSpreadT`): combines the type's `(loc, def_loc)` with a shallow structural kind so
/// distinct primitive/singleton/nominal types at the same location stay distinct without reading
/// `ReasonDesc`, while recursive compound types (`ObjT`, `ArrT`, `UnionT`, etc.) collapse.
fn const_fold_type_kind(t: &Type, unwrap_optional: bool) -> crate::type_::ConstFoldTypeKind {
    use flow_typing_generics::GenericId;

    use crate::type_::ArrType;
    use crate::type_::CanonicalRendersForm;
    use crate::type_::ConstFoldTypeKind;
    use crate::type_::DefTInner;
    use crate::type_::EnumInfoInner;
    use crate::type_::nominal;
    match t.deref() {
        TypeInner::OpenT(_) => ConstFoldTypeKind::Open,
        TypeInner::DefT(_, def_t) => match def_t.deref() {
            DefTInner::NumGeneralT(_) => ConstFoldTypeKind::Num,
            DefTInner::StrGeneralT(_) => ConstFoldTypeKind::Str,
            DefTInner::BoolGeneralT => ConstFoldTypeKind::Bool,
            DefTInner::BigIntGeneralT(_) => ConstFoldTypeKind::BigInt,
            DefTInner::EmptyT => ConstFoldTypeKind::Empty,
            DefTInner::MixedT(flavor, _) => ConstFoldTypeKind::Mixed(flavor.clone()),
            DefTInner::NullT(_) => ConstFoldTypeKind::Null,
            DefTInner::VoidT(_) => ConstFoldTypeKind::Void,
            DefTInner::TsVoidT => ConstFoldTypeKind::TsVoid,
            DefTInner::SymbolT => ConstFoldTypeKind::Symbol,
            DefTInner::UniqueSymbolT(data) => ConstFoldTypeKind::UniqueSymbol(data.symbol.dupe()),
            DefTInner::FunT(..) => ConstFoldTypeKind::Fun,
            DefTInner::ObjT(_) => ConstFoldTypeKind::Obj,
            DefTInner::ArrT(arr) => match arr.deref() {
                ArrType::ArrayAT(_) => ConstFoldTypeKind::Array,
                ArrType::ROArrayAT(_) => ConstFoldTypeKind::ROArray,
                ArrType::TupleAT(_) => ConstFoldTypeKind::Tuple,
            },
            DefTInner::ClassT(_) => ConstFoldTypeKind::Class,
            DefTInner::InstanceT(inst) => ConstFoldTypeKind::Instance(inst.inst.class_id.dupe()),
            DefTInner::SingletonStrT { value, .. } => ConstFoldTypeKind::SingletonStr(value.dupe()),
            DefTInner::NumericStrKeyT(lit) => ConstFoldTypeKind::NumericStrKey(lit.clone()),
            DefTInner::SingletonNumT { value, .. } => {
                ConstFoldTypeKind::SingletonNum(value.clone())
            }
            DefTInner::SingletonBoolT { value, .. } => ConstFoldTypeKind::SingletonBool(*value),
            DefTInner::SingletonBigIntT { value, .. } => {
                ConstFoldTypeKind::SingletonBigInt(value.clone())
            }
            DefTInner::TypeT(kind, _) => ConstFoldTypeKind::Type(*kind),
            DefTInner::PolyT(_) => ConstFoldTypeKind::Poly,
            DefTInner::ReactAbstractComponentT(_) => ConstFoldTypeKind::ReactAbstractComponent,
            DefTInner::RendersT(form, _) => match form.deref() {
                CanonicalRendersForm::IntrinsicRenders(name) => {
                    ConstFoldTypeKind::IntrinsicRenders(name.dupe())
                }
                CanonicalRendersForm::NominalRenders { renders_id, .. } => {
                    ConstFoldTypeKind::NominalRenders(renders_id.dupe())
                }
                CanonicalRendersForm::StructuralRenders {
                    renders_variant, ..
                } => ConstFoldTypeKind::StructuralRenders(*renders_variant),
                CanonicalRendersForm::DefaultRenders => ConstFoldTypeKind::DefaultRenders,
            },
            DefTInner::EnumValueT(info) => match &***info {
                EnumInfoInner::ConcreteEnum(concrete) => {
                    ConstFoldTypeKind::EnumValue(concrete.enum_id.dupe())
                }
                EnumInfoInner::AbstractEnum { .. } => ConstFoldTypeKind::AbstractEnumValue,
            },
            DefTInner::EnumObjectT { enum_info, .. } => match &***enum_info {
                EnumInfoInner::ConcreteEnum(concrete) => {
                    ConstFoldTypeKind::EnumObject(concrete.enum_id.dupe())
                }
                EnumInfoInner::AbstractEnum { .. } => ConstFoldTypeKind::AbstractEnumObject,
            },
        },
        TypeInner::EvalT { .. } => ConstFoldTypeKind::Eval,
        TypeInner::GenericT(data) => match &data.id {
            GenericId::Bound(bound) => ConstFoldTypeKind::Generic(None, bound.generic.id.dupe()),
            GenericId::Op(op, spread) => {
                ConstFoldTypeKind::Generic(Some(*op), spread.first().generic.id.dupe())
            }
        },
        TypeInner::PlaceholderT(_) => ConstFoldTypeKind::Placeholder,
        TypeInner::ThisInstanceT(data) => {
            ConstFoldTypeKind::ThisInstance(data.instance.inst.class_id.dupe())
        }
        TypeInner::ThisTypeAppT(_) => ConstFoldTypeKind::ThisTypeApp,
        TypeInner::TypeAppT(_) => ConstFoldTypeKind::TypeApp,
        TypeInner::FunProtoT(_) => ConstFoldTypeKind::FunProto,
        TypeInner::ObjProtoT(_) => ConstFoldTypeKind::ObjProto,
        TypeInner::NullProtoT(_) => ConstFoldTypeKind::NullProto,
        TypeInner::IntersectionT(..) => ConstFoldTypeKind::Intersection,
        TypeInner::UnionT(..) => {
            if unwrap_optional && let Some(inner) = optional_slot_type(t) {
                ConstFoldTypeKind::Optional(Box::new(const_fold_type_kind(&inner, false)))
            } else {
                ConstFoldTypeKind::Union
            }
        }
        TypeInner::KeysT(..) => ConstFoldTypeKind::Keys,
        TypeInner::TemplateLiteralT { .. } => ConstFoldTypeKind::TemplateLiteral,
        TypeInner::StringMappingT { kind, .. } => ConstFoldTypeKind::StringMapping(*kind),
        TypeInner::AnnotT(..) => ConstFoldTypeKind::Annot,
        TypeInner::NominalT { nominal_type, .. } => match &nominal_type.nominal_id {
            nominal::Id::StuckEval(
                nominal::StuckEvalKind::StuckEvalForGenericallyMappedObject(_),
            ) => ConstFoldTypeKind::NominalStuckGenericMappedObj,
            id => ConstFoldTypeKind::Nominal(id.clone()),
        },
        TypeInner::NamespaceT(_) => ConstFoldTypeKind::Namespace,
        TypeInner::AnyT(..) => ConstFoldTypeKind::Any,
    }
}

pub fn const_fold_type_key(t: &Type) -> crate::type_::ConstFoldTypeKey {
    let r = reason_of_t(t);
    crate::type_::ConstFoldTypeKey {
        loc: r.loc().dupe(),
        def_loc: r.def_loc().dupe(),
        annot_loc: r.annot_loc().map(Dupe::dupe),
        kind: const_fold_type_kind(t, true),
    }
}

/// Whether `t` is a leaf type containing no nested types, type variables, placeholders, or free
/// type parameters.
pub fn is_atomic_leaf_type(t: &Type) -> bool {
    use crate::type_::DefTInner;
    matches!(
        t.deref(),
        TypeInner::DefT(
            _,
            deref!(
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
                    | DefTInner::SingletonNumT { .. }
                    | DefTInner::SingletonBoolT { .. }
                    | DefTInner::SingletonBigIntT { .. }
                    | DefTInner::NumericStrKeyT(_)
            ),
        ) | TypeInner::FunProtoT(_)
            | TypeInner::ObjProtoT(_)
            | TypeInner::NullProtoT(_)
    )
}
