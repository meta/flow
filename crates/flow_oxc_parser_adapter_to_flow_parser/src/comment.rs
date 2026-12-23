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

/// Extract `Program.comments` from the comments before the first
/// directive/statement, matching `flow_parser::parser_env::eat::program_comments`:
/// - If any comment before the first token contains `@flow`, consume
///   through the last such comment.
/// - Otherwise, if the very first comment is a `/** ... */` block
///   comment, consume just that comment.
///
/// Returns `(consumed_count, program_comments)`.
pub fn extract_program_comments(
    spans: &SpanConverter<'_>,
    comments: &[OxcComment],
    first_token_start: u32,
) -> (usize, Option<Syntax<Loc, ()>>) {
    let prefix_len = comments.partition_point(|c| c.span.end <= first_token_start);
    let prefix = &comments[..prefix_len];
    let consumed = if let Some(idx) = prefix
        .iter()
        .rposition(|c| spans.slice(c.content_span()).contains("@flow"))
    {
        idx + 1
    } else if prefix
        .first()
        .is_some_and(|c| c.is_block() && spans.slice(c.content_span()).starts_with('*'))
    {
        1
    } else {
        0
    };
    if consumed == 0 {
        return (0, None);
    }
    let leading: Arc<[_]> = prefix[..consumed]
        .iter()
        .map(|c| convert_one_comment(spans, c))
        .collect();
    (
        consumed,
        Some(Syntax {
            leading,
            trailing: Arc::from([]),
            internal: (),
        }),
    )
}

/// Partition post-header comments into leading and trailing slices, each
/// guaranteed monotonically non-decreasing by `attached_to`.
pub fn partition_active_comments(comments: &[OxcComment]) -> (Vec<OxcComment>, Vec<OxcComment>) {
    let mut leading = Vec::new();
    let mut trailing = Vec::new();
    for c in comments {
        match c.position {
            CommentPosition::Leading => leading.push(c.clone()),
            CommentPosition::Trailing => trailing.push(c.clone()),
        }
    }
    // `retarget_no_inline_comment` can move an earlier `@__NOINLINE__` comment's `attached_to`
    // past a later comment on the same `(`. Sort only when out of order so binary search remains
    // valid.
    if !leading.is_sorted_by_key(|c| c.attached_to) {
        leading.sort_by_key(|c| c.attached_to);
    }
    (leading, trailing)
}

/// Attach leading comments associated with `start` from a sorted slice of
/// `CommentPosition::Leading` comments (with `Program.comments` already stripped).
pub fn attach_leading_comments(
    spans: &SpanConverter<'_>,
    leading_comments: &[OxcComment],
    start: u32,
) -> Option<Syntax<Loc, ()>> {
    if leading_comments.is_empty() {
        return None;
    }
    let start_idx = leading_comments.partition_point(|c| c.attached_to < start);
    if leading_comments
        .get(start_idx)
        .is_none_or(|c| c.attached_to != start)
    {
        return None;
    }
    let mut leading = Vec::new();
    for c in &leading_comments[start_idx..] {
        if c.attached_to != start {
            break;
        }
        leading.push(convert_one_comment(spans, c));
    }
    Some(Syntax {
        leading: Arc::from(leading),
        trailing: Arc::from([]),
        internal: (),
    })
}

/// Attach leading and trailing comments associated with `span` by Oxc's
/// `attached_to` token boundary (enabling JSDoc `@type`/`@typedef` and `@flowCustomError`).
pub fn attach_comments(
    spans: &SpanConverter<'_>,
    leading_comments: &[OxcComment],
    trailing_comments: &[OxcComment],
    span: Span,
) -> Option<Syntax<Loc, ()>> {
    let mut leading = Vec::new();
    if !leading_comments.is_empty() {
        let start_idx = leading_comments.partition_point(|c| c.attached_to < span.start);
        for c in &leading_comments[start_idx..] {
            if c.attached_to != span.start {
                break;
            }
            leading.push(convert_one_comment(spans, c));
        }
    }

    let mut trailing = Vec::new();
    if !trailing_comments.is_empty() {
        let end_idx = trailing_comments.partition_point(|c| c.attached_to < span.end);
        for c in &trailing_comments[end_idx..] {
            if c.attached_to != span.end {
                break;
            }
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
