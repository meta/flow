/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use super::*;

/// Returns true if flowing `any` into `u` succeeds trivially and can short-circuit.
/// Returns false if `u` needs to be handled by `__flow` (for example, uses with an
/// output collector or types that check/expand `any` specially).
pub(super) fn any_short_circuits(u: &UseT<Cx>) -> bool {
    match u.deref() {
        UseTInner::ExitRendersT {
            renders_reason: _,
            u: inner_u,
        } => any_short_circuits(inner_u),
        UseTInner::UseT(_, t) => match t.deref() {
            TypeInner::DefT(_, def_t) => match def_t.deref() {
                DefTInner::RendersT(renders_form, _) => matches!(
                    renders_form.deref(),
                    CanonicalRendersForm::StructuralRenders { .. }
                ),
                DefTInner::TypeT(..) => false,
                _ => true,
            },
            TypeInner::ThisTypeAppT(..)
            | TypeInner::TypeAppT(..)
            | TypeInner::UnionT(..)
            | TypeInner::IntersectionT(..) => false,
            _ => true,
        },
        UseTInner::HasOwnPropT(..)
        | UseTInner::ImplementsT(..)
        | UseTInner::SetPrivatePropT(..)
        | UseTInner::SuperT(..)
        | UseTInner::ConcretizeTypeAppsT(..) => true,
        UseTInner::ArrRestT(..)
        | UseTInner::CallT(..)
        | UseTInner::CallElemT(..)
        | UseTInner::CondT(..)
        | UseTInner::ConstructorT(..)
        | UseTInner::ElemT(..)
        | UseTInner::ExtendsUseT(..)
        | UseTInner::ConditionalT(..)
        | UseTInner::GetElemT(..)
        | UseTInner::GetEnumT(..)
        | UseTInner::GetKeysT { .. }
        | UseTInner::GetPrivatePropT(..)
        | UseTInner::GetPropT(..)
        | UseTInner::GetProtoT(..)
        | UseTInner::GetStaticsT(..)
        | UseTInner::GetValuesT(..)
        | UseTInner::GetDictValuesT(..)
        | UseTInner::FilterOptionalT(..)
        | UseTInner::FilterMaybeT(..)
        | UseTInner::DeepReadOnlyT(..)
        | UseTInner::HooklikeT(..)
        | UseTInner::ConcretizeT(..)
        | UseTInner::ResolveUnionT(..)
        | UseTInner::LookupT(..)
        | UseTInner::MapTypeT(..)
        | UseTInner::MethodT(..)
        | UseTInner::MixinT(..)
        | UseTInner::ObjKitT(..)
        | UseTInner::ObjRestT(..)
        | UseTInner::ObjTestProtoT(..)
        | UseTInner::OptionalIndexedAccessT(..)
        | UseTInner::PrivateMethodT(..)
        | UseTInner::ReactKitT(..)
        | UseTInner::ReposLowerT { .. }
        | UseTInner::ReposUseT(..)
        | UseTInner::ResolveSpreadT(..)
        | UseTInner::SealGenericT(..)
        | UseTInner::SetElemT(..)
        | UseTInner::SetPropT(..)
        | UseTInner::SpecializeT(..)
        | UseTInner::TestPropT(..)
        | UseTInner::ThisSpecializeT(..)
        | UseTInner::ToStringT { .. }
        | UseTInner::GetKeysDictKeyT { .. }
        | UseTInner::ValueToTypeReferenceT(..)
        | UseTInner::EvalTypeDestructorT(..)
        | UseTInner::ConvertEmptyPropsToMixedT(..) => false,
    }
}

/// Returns true if flowing `l` into `any` succeeds trivially and can short-circuit.
/// Returns false if `l` needs to be handled by `__flow`.
pub(super) fn any_use_short_circuits(l: &Type) -> bool {
    match l.deref() {
        TypeInner::DefT(_, def_t) => !matches!(def_t.deref(), DefTInner::PolyT(_)),
        TypeInner::NominalT {
            reason: _,
            nominal_type,
        } if nominal_type.nominal_id == nominal::Id::InternalEnforceUnionOptimized => false,
        TypeInner::ThisInstanceT(..)
        | TypeInner::EvalT { .. }
        | TypeInner::UnionT(..)
        | TypeInner::IntersectionT(..)
        | TypeInner::ThisTypeAppT(..)
        | TypeInner::NamespaceT(_) => false,
        _ => true,
    }
}
