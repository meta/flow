/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;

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
}
