/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ops::Deref;

use dupe::Dupe;
use flow_typing_type::type_::DefTInner;
use flow_typing_type::type_::Literal;
use flow_typing_type::type_::Type;
use flow_typing_type::type_::TypeInner;
use flow_typing_type::type_::empty_t;
use flow_typing_type::type_util;

use super::Normalizer;
use super::disjoint;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScalarDomain {
    Str,
    Num,
    BigInt,
    Bool,
}

fn scalar_domain(t: &Type) -> Option<ScalarDomain> {
    match t.deref() {
        TypeInner::DefT(_, def_t) => match def_t.deref() {
            DefTInner::StrGeneralT(Literal::AnyLiteral) | DefTInner::SingletonStrT { .. } => {
                Some(ScalarDomain::Str)
            }
            DefTInner::NumGeneralT(Literal::AnyLiteral) | DefTInner::SingletonNumT { .. } => {
                Some(ScalarDomain::Num)
            }
            DefTInner::BigIntGeneralT(Literal::AnyLiteral) | DefTInner::SingletonBigIntT { .. } => {
                Some(ScalarDomain::BigInt)
            }
            DefTInner::BoolGeneralT | DefTInner::SingletonBoolT { .. } => Some(ScalarDomain::Bool),
            _ => None,
        },
        _ => None,
    }
}

/// Scalar members with no value in common, such as two domains or two distinct
/// singletons, make the result `empty`, even if other members are not scalars.
/// Otherwise a singleton absorbs the general type of its domain (`string & 'a'`
/// is `'a'`).
pub(super) fn normalize(normalizer: &Normalizer<'_>, members: &[Type]) -> Option<Type> {
    let scalars: Vec<(&Type, ScalarDomain)> = members
        .iter()
        .filter_map(|t| Some((t, scalar_domain(t)?)))
        .collect();
    let has_disjoint_scalars = scalars.iter().enumerate().any(|(i, &(t1, d1))| {
        scalars[i + 1..]
            .iter()
            .any(|&(t2, d2)| d1 != d2 || disjoint::ground_types_differ(t1, t2))
    });
    if has_disjoint_scalars {
        return Some(empty_t::make(normalizer.reason.dupe()));
    }
    if scalars.len() < members.len() {
        return None;
    }
    scalars
        .iter()
        .find(|&&(t1, _)| {
            scalars
                .iter()
                .all(|&(t2, _)| type_util::quick_subtype(None::<&mut fn(&Type)>, t1, t2))
        })
        .map(|&(t, _)| t.dupe())
}
