/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;

use crate::reason::Name;
use crate::reason::VirtualReasonDesc;

/// The location and description from a reason that an error actually renders.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize
)]
pub struct ErrorReference<L: Dupe> {
    pub loc: L,
    pub desc: Option<VirtualReasonDesc<L>>,
}

impl<L: Dupe> ErrorReference<L> {
    /// Creates a reference with an explicitly selected location and description.
    pub fn new(loc: L, desc: Option<VirtualReasonDesc<L>>) -> Self {
        Self { loc, desc }
    }

    /// Maps the reference location and any locations embedded in its description.
    pub fn map_locs<M: Dupe, F>(&self, f: &F) -> ErrorReference<M>
    where
        F: Fn(&L) -> M,
    {
        ErrorReference::new(
            f(&self.loc),
            self.desc.as_ref().map(|desc| desc.map_locs(f)),
        )
    }
}

/// What a polymorphic type application refers to in type-argument arity errors.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize
)]
pub enum TypeArgArityTarget<L: Dupe> {
    Reference(ErrorReference<L>),
    Component(L, Option<FlowSmolStr>),
    FunctionType(L),
    Type(L),
}

impl<L: Dupe> TypeArgArityTarget<L> {
    pub fn loc(&self) -> &L {
        match self {
            Self::Reference(r) => &r.loc,
            Self::Component(loc, _) | Self::FunctionType(loc) | Self::Type(loc) => loc,
        }
    }

    pub fn with_loc(self, loc: L) -> Self {
        match self {
            Self::Reference(r) => Self::Reference(ErrorReference::new(loc, r.desc)),
            Self::Component(_, name) => Self::Component(loc, name),
            Self::FunctionType(_) => Self::FunctionType(loc),
            Self::Type(_) => Self::Type(loc),
        }
    }

    pub fn map_locs<M: Dupe, F>(&self, f: &F) -> TypeArgArityTarget<M>
    where
        F: Fn(&L) -> M,
    {
        match self {
            Self::Reference(r) => TypeArgArityTarget::Reference(r.map_locs(f)),
            Self::Component(loc, name) => TypeArgArityTarget::Component(f(loc), name.dupe()),
            Self::FunctionType(loc) => TypeArgArityTarget::FunctionType(f(loc)),
            Self::Type(loc) => TypeArgArityTarget::Type(f(loc)),
        }
    }
}

#[derive(
    Debug,
    Clone,
    Dupe,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Copy,
    serde::Serialize,
    serde::Deserialize
)]
pub enum ExpressionFunctionKind {
    Normal,
    Async,
    Generator,
    AsyncGenerator,
    Unknown,
}

#[derive(
    Debug,
    Clone,
    Dupe,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize
)]
pub enum ExpressionReferenceKind {
    Code(FlowSmolStr),
    ObjectLiteral,
    ArrayLiteral,
    Function(ExpressionFunctionKind),
    EmptyString,
    TemplateString,
    Undefined,
    Void,
    Property(Option<Name>),
    ReactElement(Option<FlowSmolStr>),
    Expression,
}

#[derive(
    Debug,
    Clone,
    Dupe,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize
)]
pub struct ExpressionReferenceData<L: Dupe> {
    pub loc: L,
    pub kind: ExpressionReferenceKind,
}

#[derive(
    Debug,
    Clone,
    Dupe,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize
)]
pub struct NamedReferenceData<L: Dupe> {
    pub loc: L,
    pub name: FlowSmolStr,
}

#[derive(
    Debug,
    Clone,
    Copy,
    Dupe,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    serde::Serialize,
    serde::Deserialize
)]
pub enum FunctionReferenceKind {
    Function,
    FunctionType,
    DefaultConstructor,
    RecordConstructor,
}
