// @lint-ignore-every LICENSELINT
// (c) Meta Platforms, Inc. and affiliates. Confidential and proprietary.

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
