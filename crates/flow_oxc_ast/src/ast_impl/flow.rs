/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Flow Definitions

use crate::ast::*;

impl FlowRendersOperator {
    /// Keyword as it would appear in the source code.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "renders",
            Self::Maybe => "renders?",
            Self::Star => "renders*",
        }
    }
}

impl FlowEnumExplicitType {
    /// Type name as it would appear after `of` in the source code.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Boolean => "boolean",
            Self::Number => "number",
            Self::String => "string",
            Self::Symbol => "symbol",
            Self::BigInt => "bigint",
        }
    }
}
