/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Flow extensions to Oxc's JavaScript and TypeScript productions.

mod matching;
mod react;
mod record;
pub(crate) mod recovery;
mod statement;
mod types;

use flow_oxc_span::SourceType;

/// How the lexer treats Flow comment syntax (`/*: T */`, `/*:: ... */`, `/*flow-include ... */`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlowCommentSyntaxMode {
    /// Treat Flow comment syntax as ordinary block comments in every file.
    #[default]
    IgnoreAll,
    /// Recognize Flow comment syntax in every Flow file.
    Recognize,
    /// Ignore Flow comment syntax in files whose leading docblock contains `@format`.
    IgnoreFileWithFormatDirective,
    /// Recognize Flow comment syntax only in files whose leading docblock contains `@noformat`.
    RecognizeOnlyForFileWithNoformat,
}

impl FlowCommentSyntaxMode {
    const fn recognized(self, has_format: bool, has_noformat: bool) -> bool {
        match self {
            Self::Recognize => true,
            Self::IgnoreFileWithFormatDirective => !has_format,
            Self::IgnoreAll => false,
            Self::RecognizeOnlyForFileWithNoformat => has_noformat,
        }
    }
}

/// Whether Flow comment syntax should be lexed as tokens for this file.
///
/// For the docblock-sensitive modes, only the file's leading block comment counts as the docblock
/// when nothing but an optional BOM, a `#!` line, and whitespace precedes it (matching Prettier
/// and `flow_parser`).
pub fn comment_syntax_enabled(
    source_type: SourceType,
    source_text: &str,
    mode: FlowCommentSyntaxMode,
) -> bool {
    if !source_type.is_flow() {
        return false;
    }
    match mode {
        FlowCommentSyntaxMode::Recognize => true,
        FlowCommentSyntaxMode::IgnoreAll => false,
        FlowCommentSyntaxMode::IgnoreFileWithFormatDirective
        | FlowCommentSyntaxMode::RecognizeOnlyForFileWithNoformat => {
            let (has_format, has_noformat) = leading_docblock_format_directives(source_text);
            mode.recognized(has_format, has_noformat)
        }
    }
}

fn leading_docblock_format_directives(source_text: &str) -> (bool, bool) {
    let rest = source_text.strip_prefix('\u{feff}').unwrap_or(source_text);
    let rest = if let Some(interpreter) = rest.strip_prefix("#!") {
        let Some(end) = interpreter.find(['\r', '\n', '\u{2028}', '\u{2029}']) else {
            return (false, false);
        };
        &interpreter[end..]
    } else {
        rest
    };
    let Some(after_open) = rest.trim_start().strip_prefix("/*") else {
        return (false, false);
    };
    let text = after_open
        .split_once("*/")
        .map_or(after_open, |(text, _)| text);
    let mut has_format = false;
    let mut has_noformat = false;
    for word in text.split([' ', '\t', '\r', '\n', '\\', '*', '/']) {
        if word == "@format" {
            has_format = true;
        } else if word == "@noformat" {
            has_noformat = true;
        }
    }
    (has_format, has_noformat)
}

/// A Flow source, or a JavaScript source with a leading `@flow` or `@noflow` pragma.
/// Directives such as `'use strict';` may precede the docblock.
pub fn is_flow(source_type: SourceType, source_text: &str) -> bool {
    source_type.is_flow() || (source_type.is_javascript() && has_flow_pragma(source_text))
}

fn has_flow_pragma(source_text: &str) -> bool {
    let mut rest = source_text.trim_start_matches('\u{feff}');
    if rest.starts_with("#!") {
        let Some(end) = rest.find(['\r', '\n', '\u{2028}', '\u{2029}']) else {
            return false;
        };
        rest = &rest[end..];
    }
    let mut in_docblock = false;
    loop {
        rest = rest.trim_start();
        let (comment, after) = if let Some(line) = rest.strip_prefix("//") {
            let end = line
                .find(['\r', '\n', '\u{2028}', '\u{2029}'])
                .unwrap_or(line.len());
            line.split_at(end)
        } else if let Some(block) = rest.strip_prefix("/*") {
            let Some(end) = block.find("*/") else {
                return false;
            };
            (&block[..end], &block[end + 2..])
        } else if !in_docblock && let Some(after) = rest.strip_prefix(';') {
            rest = after;
            continue;
        } else if !in_docblock
            && let Some(quote) = rest.chars().next().filter(|c| matches!(c, '\'' | '"'))
            && let Some(end) = rest[1..].find(quote)
        {
            rest = &rest[end + 2..];
            continue;
        } else {
            return false;
        };
        in_docblock = true;
        if comment
            .split(|c: char| c.is_whitespace() || c == '*')
            .any(|word| word == "@flow" || word == "@noflow")
        {
            return true;
        }
        rest = after;
    }
}
