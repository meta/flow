/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Error types produced when lowering `flow_oxc_ast` into stock `oxc_ast`.

use oxc_span::Span;
use thiserror::Error;

/// Error returned when a Flow AST construct cannot be lowered to stock `oxc_ast`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LoweringError {
    #[error("lowering error at {}..{}: {message}", span.start, span.end)]
    Syntax { span: Span, message: String },

    #[error("unsupported Flow construct `{construct}` at {}..{}", span.start, span.end)]
    Unsupported { span: Span, construct: &'static str },
}

impl LoweringError {
    pub fn syntax(span: Span, message: impl Into<String>) -> Self {
        Self::Syntax {
            span,
            message: message.into(),
        }
    }

    pub fn unsupported(span: Span, construct: &'static str) -> Self {
        Self::Unsupported { span, construct }
    }
}
