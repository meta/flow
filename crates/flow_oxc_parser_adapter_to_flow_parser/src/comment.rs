/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Comment and diagnostic conversion from Oxc into `flow_parser` structures.

use std::sync::Arc;

use flow_oxc_ast::ast::Comment as OxcComment;
use flow_oxc_ast::ast::CommentNewlines;
use flow_oxc_ast::ast::CommentPosition;
use flow_oxc_diagnostics::OxcDiagnostic;
use flow_oxc_span::Span;
use flow_parser::ast::Comment;
use flow_parser::ast::CommentKind;
use flow_parser::ast::Syntax;
use flow_parser::loc::Loc;
use flow_parser::parse_error::ParseError;

use crate::span::SpanConverter;

fn convert_one_comment(spans: &SpanConverter<'_>, comment: &OxcComment) -> Comment<Loc> {
    let kind = if comment.is_block() {
        CommentKind::Block
    } else {
        CommentKind::Line
    };
    let text = spans.slice(comment.content_span());
    let on_newline = comment.newlines.contains(CommentNewlines::Leading);
    Comment {
        loc: spans.loc(comment.span),
        kind,
        text: Arc::from(text),
        on_newline,
    }
}

/// Convert all Oxc source comments into `flow_parser` [`Comment`]s.
pub fn convert_comments(spans: &SpanConverter<'_>, comments: &[OxcComment]) -> Arc<[Comment<Loc>]> {
    comments
        .iter()
        .map(|comment| convert_one_comment(spans, comment))
        .collect()
}

/// Attach leading and trailing comments associated with `span` by Oxc's
/// `attached_to` token boundary (enabling JSDoc `@type`/`@typedef` and `@flowCustomError`).
pub fn attach_comments(
    spans: &SpanConverter<'_>,
    comments: &[OxcComment],
    span: Span,
) -> Option<Syntax<Loc, ()>> {
    if comments.is_empty() {
        return None;
    }
    let mut leading = Vec::new();
    let start_idx = comments.partition_point(|c| c.attached_to < span.start);
    for c in &comments[start_idx..] {
        if c.attached_to > span.start {
            break;
        }
        if c.position == CommentPosition::Leading {
            leading.push(convert_one_comment(spans, c));
        }
    }

    let mut trailing = Vec::new();
    let end_idx = comments.partition_point(|c| c.attached_to < span.end);
    for c in &comments[end_idx..] {
        if c.attached_to > span.end {
            break;
        }
        if c.position == CommentPosition::Trailing {
            trailing.push(convert_one_comment(spans, c));
        }
    }

    if leading.is_empty() && trailing.is_empty() {
        return None;
    }
    Some(Syntax {
        leading: Arc::from(leading),
        trailing: Arc::from(trailing),
        internal: (),
    })
}

/// Convert Oxc parser diagnostics into `flow_parser` `(Loc, ParseError)` pairs.
pub fn convert_diagnostics(
    spans: &SpanConverter<'_>,
    diagnostics: &[OxcDiagnostic],
) -> Vec<(Loc, ParseError)> {
    diagnostics
        .iter()
        .map(|diag| {
            let span = diag
                .labels
                .iter()
                .find(|l| l.primary())
                .or_else(|| diag.labels.first())
                .map_or_else(|| Span::empty(0), |l| l.span());
            let loc = spans.loc(span);
            (loc, ParseError::Unexpected(diag.message.to_string()))
        })
        .collect()
}
