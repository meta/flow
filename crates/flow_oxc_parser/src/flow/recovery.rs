/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Minimal fatal-error recovery for IDE/LSP queries (autocomplete, `autoCloseJsx`,
//! `dump-types`). Enabled only when [`crate::ParseOptions::recover_on_fatal_error`] is set.

use std::mem;

use flow_oxc_allocator::ArenaBox;
use flow_oxc_allocator::ArenaVec;
use flow_oxc_ast::ast::*;
use flow_oxc_span::GetSpan;
use flow_oxc_span::SPAN;
use flow_oxc_span::Span;
use flow_oxc_str::Ident;
use flow_oxc_str::Str;

use crate::ParserConfig as Config;
use crate::ParserImpl;
use crate::comment_attachment::ListComments;
use crate::diagnostics;
use crate::js::CoverElement;
use crate::lexer::Kind;
use crate::lexer::LexerCheckpoint;
use crate::lexer::Token;

/// Saved lexer position from the first fatal error in a statement so statement
/// loops can rewind and resume at the next statement boundary.
pub(crate) struct FatalRecovery<'a> {
    lexer_checkpoint: LexerCheckpoint<'a>,
    token: Token,
    prev_token_end: u32,
}

impl<'a, C: Config> ParserImpl<'a, C> {
    #[cold]
    pub(crate) fn save_fatal_recovery(&mut self) {
        self.fatal_recovery = Some(FatalRecovery {
            lexer_checkpoint: self.lexer.checkpoint(),
            token: self.token,
            prev_token_end: self.prev_token_end,
        });
    }

    /// Record a fatal error from the current statement, rewind the lexer to the
    /// failure point, and synchronize to the next statement boundary.
    #[cold]
    pub(crate) fn recover_from_fatal_error(
        &mut self,
        stmt_start: u32,
        is_top_level: bool,
        list_comments: &mut ListComments,
    ) {
        let Some(rec) = self.fatal_recovery.take() else {
            return;
        };
        if rec.token.kind() == Kind::Eof {
            // Nothing left to recover; leave `self.fatal_error` intact for
            // `top_level_await.rs` and `lib.rs` terminal error/token handling.
            return;
        }
        let Some(fatal) = self.fatal_error.take() else {
            return;
        };
        self.errors.truncate(fatal.errors_len);
        if self.lexer.errors.len() < rec.lexer_checkpoint.errors_len() {
            // `set_unexpected` popped a lexer error into `fatal.error`; restore it
            // so `top_level_await` checkpoints never see `lexer.errors` shrink.
            self.lexer.errors.push(fatal.error);
        } else {
            self.error(fatal.error);
        }

        if self.has_assigned_comments() {
            self.rewind_comments(rec.prev_token_end, rec.token.start());
        }
        self.lexer.rewind(rec.lexer_checkpoint);
        self.token = rec.token;
        self.prev_token_end = rec.prev_token_end;
        self.lexer.set_in_jsx_tag(false);

        if self.at(Kind::Undetermined) {
            let ended_with_newline = self.cur_src().ends_with(['\n', '\r']);
            self.bump_any();
            if ended_with_newline
                || self.at(Kind::Eof)
                || (!is_top_level && self.at(Kind::RCurly))
                || self.cur_token().is_on_new_line()
            {
                *list_comments = self.start_list_comments();
                return;
            }
        }
        if self.at(Kind::Semicolon) {
            self.bump_any();
            *list_comments = self.start_list_comments();
            return;
        }
        if self.at(Kind::Eof)
            || (!is_top_level && self.at(Kind::RCurly))
            || (self.cur_start() > stmt_start && self.cur_token().is_on_new_line())
        {
            *list_comments = self.start_list_comments();
            return;
        }

        let mut advanced = self.cur_start() > stmt_start;
        while !matches!(self.cur_kind(), Kind::Eof | Kind::Undetermined) {
            if !is_top_level && self.at(Kind::RCurly) {
                break;
            }
            if self.at(Kind::Semicolon) {
                self.bump_any();
                break;
            }
            if advanced && self.cur_token().is_on_new_line() {
                break;
            }
            self.bump_any();
            advanced = true;
        }
        *list_comments = self.start_list_comments();
    }

    /// Preserve already-parsed cover-list elements on a fatal error (e.g. `(<FAUTO332` or `1;\n(`).
    #[cold]
    pub(crate) fn recover_abandoned_cover(
        &mut self,
        base: usize,
        parenthesized_base: usize,
    ) -> Expression<'a> {
        let len = self.state.cover_elements.len();
        let recovered = if len > base {
            let mut exprs = ArenaVec::with_capacity_in(len - base, self);
            for i in base..len {
                let placeholder = CoverElement::Identifier {
                    span: SPAN,
                    name: Ident::empty(),
                };
                match mem::replace(&mut self.state.cover_elements[i], placeholder) {
                    CoverElement::Expression(expr) if expr.span() != SPAN => exprs.push(expr),
                    CoverElement::Identifier { span, name } => {
                        exprs.push(Expression::Identifier(IdentifierReference::boxed(
                            span, name, self,
                        )));
                    }
                    _ => {}
                }
            }
            match exprs.len() {
                0 => None,
                1 => exprs.pop(),
                _ => {
                    let start = exprs.first().map_or(0, |e| e.span().start);
                    let end = exprs
                        .iter()
                        .map(|e| e.span().end)
                        .max()
                        .unwrap_or(start)
                        .max(start);
                    Some(Expression::new_sequence_expression(
                        Span::new(start, end),
                        exprs,
                        self,
                    ))
                }
            }
        } else {
            None
        };
        self.state.cover_elements.truncate(base);
        self.state.cover_parenthesized.truncate(parenthesized_base);
        recovered.unwrap_or_else(|| {
            let pos = self
                .fatal_recovery
                .as_ref()
                .map_or_else(|| self.cur_start(), |r| r.token.start());
            Expression::new_null_literal(Span::empty(pos), self)
        })
    }

    /// Recover a missing or unterminated-string expression at the cursor (`obj[`, `obj["AUTO332`, `const a = ;`, `prop1: ,`).
    #[cold]
    pub(crate) fn recover_missing_expression(&mut self) -> Expression<'a> {
        if let Some(lit) = self.recover_unterminated_string_literal() {
            return Expression::StringLiteral(lit);
        }
        let pos = self.cur_start();
        if self.at(Kind::Comma) {
            self.error(diagnostics::unexpected_token(self.cur_token().span()));
        } else {
            self.set_unexpected();
        }
        Expression::new_null_literal(Span::empty(pos), self)
    }

    /// Recover an unterminated string literal inside a type index (`O["AUTO332`, `O?.["AUTO332`).
    #[cold]
    pub(crate) fn recover_unterminated_string_type(&mut self) -> Option<TSType<'a>> {
        let lit = self.recover_unterminated_string_literal()?;
        let span = lit.span;
        Some(TSType::new_ts_literal_type(
            span,
            TSLiteral::StringLiteral(lit),
            self,
        ))
    }

    /// Recover an unterminated string literal at `Kind::Undetermined`, keeping the
    /// lexer token span (including any line terminator, matching `flow_parser` so
    /// autocomplete edit ranges do not clobber trailing tokens like `;`) while
    /// advancing `prev_token_end` so parent spans enclose the recovered node.
    #[cold]
    pub(crate) fn recover_unterminated_string_literal(
        &mut self,
    ) -> Option<ArenaBox<'a, StringLiteral<'a>>> {
        let (span, raw, value) = self.unterminated_string_parts()?;
        self.set_unexpected();
        self.prev_token_end = span.end;
        Some(StringLiteral::boxed(
            span,
            Str::from(value),
            Some(Str::from(raw)),
            self,
        ))
    }

    pub(crate) fn is_unterminated_string(&self) -> bool {
        self.unterminated_string_parts().is_some()
    }

    fn unterminated_string_parts(&self) -> Option<(Span, &'a str, &'a str)> {
        if !self.at(Kind::Undetermined) {
            return None;
        }
        let span = self.cur_token().span();
        let raw = self.cur_src();
        let unquoted = raw.strip_prefix('"').or_else(|| raw.strip_prefix('\''))?;
        Some((span, raw, unquoted.trim_end_matches(['\r', '\n'])))
    }
}

#[cfg(test)]
mod tests {
    use flow_oxc_allocator::Allocator;
    use flow_oxc_ast::ast::Statement;
    use flow_oxc_span::GetSpan;
    use flow_oxc_span::SourceType;

    use crate::ParseOptions;
    use crate::Parser;

    fn flow_source_type() -> SourceType {
        SourceType::unambiguous().with_flow(true)
    }

    fn parse_flow_recover(source: &str) -> (usize, usize) {
        let allocator = Allocator::default();
        let ret = Parser::new(&allocator, source, flow_source_type())
            .with_options(ParseOptions {
                recover_on_fatal_error: true,
                ..ParseOptions::default()
            })
            .parse();
        (ret.program.body.len(), ret.diagnostics.len())
    }

    #[test]
    fn top_level_await_with_prior_lexer_error_and_eof_fatal_does_not_panic() {
        let allocator = Allocator::default();
        let ret = Parser::new(
            &allocator,
            "'\\u{zz}';\nawait(1);\n(",
            SourceType::unambiguous(),
        )
        .with_options(ParseOptions {
            recover_on_fatal_error: true,
            ..ParseOptions::default()
        })
        .parse();
        assert!(!ret.diagnostics.is_empty());
        assert!(ret.program.body.len() >= 2);
    }

    #[test]
    fn abandoned_cover_sequence_span_is_never_inverted() {
        let allocator = Allocator::default();
        let ret = Parser::new(&allocator, "(a, new.x", flow_source_type())
            .with_options(ParseOptions {
                recover_on_fatal_error: true,
                ..ParseOptions::default()
            })
            .parse();
        assert!(!ret.diagnostics.is_empty());
        for stmt in &ret.program.body {
            let s = stmt.span();
            assert!(s.start <= s.end, "inverted span: {s:?}");
        }
    }

    #[test]
    fn lf_unterminated_string_keeps_next_statement() {
        let (stmts, errs) = parse_flow_recover("const a = \"unterminated\nconst b = 1;\n");
        assert!(errs >= 1);
        assert_eq!(stmts, 2);
    }

    #[test]
    fn object_missing_comma_does_not_swallow_next_const_statement() {
        let (stmts, errs) = parse_flow_recover("const x = {\n  a: 1\nconst y = 2;\n");
        assert!(errs >= 1);
        assert_eq!(stmts, 2);
    }

    #[test]
    fn call_argument_unterminated_string_recovers_argument_and_enclosing_span() {
        let allocator = Allocator::default();
        let ret = Parser::new(&allocator, "f('AUTO332", flow_source_type())
            .with_options(ParseOptions {
                recover_on_fatal_error: true,
                ..ParseOptions::default()
            })
            .parse();
        assert!(!ret.diagnostics.is_empty());
        let Some(Statement::ExpressionStatement(es)) = ret.program.body.first() else {
            panic!("expected expression statement");
        };
        let flow_oxc_ast::ast::Expression::CallExpression(call) = &es.expression else {
            panic!("expected call expression");
        };
        assert_eq!(call.arguments.len(), 1);
        assert!(call.span.end >= call.arguments[0].span().end);
    }

    #[test]
    fn indexed_access_unterminated_string_encloses_child_span() {
        let allocator = Allocator::default();
        let ret = Parser::new(&allocator, "type T = O[\"AUTO332", flow_source_type())
            .with_options(ParseOptions {
                recover_on_fatal_error: true,
                ..ParseOptions::default()
            })
            .parse();
        assert!(!ret.diagnostics.is_empty());
        let Some(Statement::TSTypeAliasDeclaration(decl)) = ret.program.body.first() else {
            panic!("expected type alias");
        };
        assert!(decl.span.end >= decl.type_annotation.span().end);
    }

    #[test]
    fn comments_after_recovered_fatal_error_do_not_violate_debug_assert() {
        let (stmts, errs) = parse_flow_recover(
            "const y = { : \"foo\" };\n// comment 1\nconst z = 'unterminated\n// comment 2\nconst ok = 1;\n",
        );
        assert!(errs >= 2);
        assert!(stmts >= 2);
    }
}
