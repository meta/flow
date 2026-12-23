/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Flow match statements, expressions and patterns.

use flow_oxc_allocator::ArenaBox;
use flow_oxc_allocator::ArenaVec;
use flow_oxc_ast::ast::*;
use flow_oxc_span::Span;
use flow_oxc_syntax::operator::UnaryOperator;

use crate::Context;
use crate::ParserConfig as Config;
use crate::ParserImpl;
use crate::StatementContext;
use crate::diagnostics;
use crate::lexer::Kind;

impl<'a, C: Config> ParserImpl<'a, C> {
    /// Only the same-line `match (` prefix is contextual. Parse the arguments once, as JS,
    /// before committing to a match on seeing a same-line `{` after the closing `)`.
    pub(crate) fn is_flow_match(&mut self) -> bool {
        if !self.source_type.is_flow()
            || !self.at(Kind::Ident)
            || self.cur_src() != "match"
            || self.state.flow_match_statement_start == Some(self.cur_start())
        {
            return false;
        }
        let next = self.lexer.peek_token();
        next.kind() == Kind::LParen && !next.is_on_new_line()
    }

    pub(crate) fn parse_flow_match_statement(&mut self) -> Statement<'a> {
        let start = self.cur_start();
        let opening = self.lexer.peek_token().start();
        let pure_comments = self.lexer.trivia_builder.previous_token_pure_comments();
        // Use the normal expression parser for the whole statement, including any call
        // continuations. Only the initial `match` is reserved for statement disambiguation;
        // matches in arguments are still expressions. A `{` ends the call without ASI.
        let outer = self.state.flow_match_statement_start.replace(start);
        let expr = self.parse_expr();
        self.state.flow_match_statement_start = outer;
        if !self.at(Kind::LCurly)
            || self.cur_token().is_on_new_line()
            || !matches!(&expr, Expression::CallExpression(call) if matches!(&call.callee, Expression::Identifier(id) if id.span.start == start))
        {
            return self.parse_expression_statement(start, expr);
        }
        if let Some((comment_start, comment_end)) = pure_comments {
            // `parse_expr` applied leading pure annotations to the provisional `match(...)` call;
            // undo that now that the call is discarded in favor of a `FlowMatchStatement`.
            let trivia = &mut self.lexer.trivia_builder;
            for comment in &mut trivia.comments[comment_start as usize..comment_end.get() as usize]
            {
                if comment.content == CommentContent::Pure {
                    comment.content = CommentContent::PureNotApplied;
                }
                if comment.node_id.replace(None).is_some() {
                    trivia.unassigned_comments += 1;
                }
            }
        }
        let argument = self.flow_match_argument(opening, expr);
        let cases = self.parse_normal_list(Kind::LCurly, Kind::RCurly, |p| {
            let start = p.cur_start();
            let (pattern, guard) = p.parse_flow_match_case_head();
            let body = p.parse_statement_list_item(StatementContext::If);
            p.bump(Kind::Comma);
            FlowMatchStatementCase::new(p.end_span(start), pattern, guard, body, p)
        });
        Statement::new_flow_match_statement(self.end_span(start), argument, cases, self)
    }

    pub(crate) fn parse_flow_match_expression(&mut self) -> Expression<'a> {
        let start = self.cur_start();
        let callee = self.parse_identifier_expression();
        let opening = self.cur_start();
        let call = self.parse_call_arguments(start, callee, false, None);
        if !self.at(Kind::LCurly) || self.cur_token().is_on_new_line() {
            return call;
        }
        let argument = self.flow_match_argument(opening, call);
        let cases = self.context(Context::In, Context::Decorator, |p| {
            p.parse_normal_list(Kind::LCurly, Kind::RCurly, |p| {
                let start = p.cur_start();
                let (pattern, guard) = p.parse_flow_match_case_head();
                let body = p.parse_assignment_expression_or_higher();
                if !p.at(Kind::RCurly) {
                    p.expect(Kind::Comma);
                }
                FlowMatchExpressionCase::new(p.end_span(start), pattern, guard, body, p)
            })
        });
        Expression::new_flow_match_expression(self.end_span(start), argument, cases, self)
    }

    fn flow_match_argument(&mut self, opening: u32, call: Expression<'a>) -> Expression<'a> {
        let Expression::CallExpression(call) = call else {
            return self.unexpected();
        };
        self.unassign_comments_keeping_annotations(call.span);
        let span = Span::new(opening, call.span.end);
        let mut arguments = call.unbox().arguments;
        if arguments.is_empty() {
            return self.fatal_error(diagnostics::empty_parenthesized_expression(span));
        }
        if arguments.len() == 1 {
            return self.flow_match_operand(arguments.remove(0));
        }
        let mut expressions = ArenaVec::with_capacity_in(arguments.len(), self);
        for arg in arguments {
            expressions.push(self.flow_match_operand(arg));
        }
        Expression::new_sequence_expression(span, expressions, self)
    }

    fn flow_match_operand(&mut self, arg: Argument<'a>) -> Expression<'a> {
        if let Argument::SpreadElement(spread) = arg {
            return self.fatal_error(diagnostics::unexpected_token(spread.span));
        }
        arg.into_expression()
    }

    fn parse_flow_match_case_head(&mut self) -> (FlowMatchPattern<'a>, Option<Expression<'a>>) {
        let pattern = self.parse_flow_match_pattern(0);
        let guard = self.eat(Kind::If).then(|| self.parse_paren_expression());
        self.expect(Kind::Arrow);
        (pattern, guard)
    }

    fn parse_flow_match_pattern(&mut self, depth: u32) -> FlowMatchPattern<'a> {
        // Only nested arrays, objects and parentheses recurse, not alternatives or members.
        if depth >= 128 {
            return self.unexpected();
        }
        let start = self.cur_start();
        self.bump(Kind::Pipe);
        let mut pattern = self.parse_flow_match_atom(depth + 1);
        if self.at(Kind::Pipe) {
            let mut patterns = ArenaVec::from_value_in(pattern, self);
            while !self.has_fatal_error() && self.eat(Kind::Pipe) {
                patterns.push(self.parse_flow_match_atom(depth + 1));
            }
            pattern = FlowMatchPattern::new_or(self.end_span(start), patterns, self);
        }
        if self.eat(Kind::As) {
            let kind = self.eat_flow_match_binding_kind();
            let id = self.parse_binding_identifier();
            pattern = FlowMatchPattern::new_as(self.end_span(start), pattern, kind, id, self);
        }
        pattern
    }

    fn parse_flow_match_atom(&mut self, depth: u32) -> FlowMatchPattern<'a> {
        let token = self.cur_token();
        let start = token.start();
        match token.kind() {
            Kind::Ident if self.cur_src() == "_" => {
                self.bump_any();
                FlowMatchPattern::new_wildcard(token.span(), self)
            }
            Kind::LParen => {
                self.bump_any();
                let pattern = self.parse_flow_match_pattern(depth);
                self.expect_closing(Kind::RParen, token.span());
                pattern
            }
            Kind::LCurly => FlowMatchPattern::Object(self.parse_flow_match_object(depth)),
            Kind::LBrack => {
                let (elements, rest) = self
                    .parse_flow_match_items(Kind::RBrack, |p| p.parse_flow_match_pattern(depth));
                FlowMatchPattern::new_array(self.end_span(start), elements, rest, self)
            }
            Kind::Plus | Kind::Minus => {
                let operator = if self.eat(Kind::Plus) {
                    UnaryOperator::UnaryPlus
                } else {
                    self.bump_any();
                    UnaryOperator::UnaryNegation
                };
                if !self.cur_kind().is_number() {
                    return self.unexpected();
                }
                let argument = self.parse_literal_expression();
                FlowMatchPattern::new_unary_expression(
                    self.end_span(start),
                    operator,
                    argument,
                    self,
                )
            }
            Kind::True | Kind::False => {
                FlowMatchPattern::BooleanLiteral(self.parse_literal_boolean())
            }
            Kind::Null => FlowMatchPattern::NullLiteral(self.parse_literal_null()),
            Kind::Str => {
                let literal = self.parse_known_literal_string();
                FlowMatchPattern::StringLiteral(self.alloc(literal))
            }
            Kind::DecimalBigInt | Kind::BinaryBigInt | Kind::OctalBigInt | Kind::HexBigInt => {
                FlowMatchPattern::BigIntLiteral(self.parse_literal_bigint())
            }
            kind if kind.is_number() => {
                FlowMatchPattern::NumericLiteral(self.parse_literal_number())
            }
            _ => {
                if let Some(binding) = self.parse_flow_match_binding() {
                    return FlowMatchPattern::Binding(binding);
                }
                self.parse_flow_match_reference(depth)
            }
        }
    }

    fn parse_flow_match_reference(&mut self, depth: u32) -> FlowMatchPattern<'a> {
        let start = self.cur_start();
        let mut base = self.parse_identifier_expression();
        while !self.has_fatal_error() {
            if self.eat(Kind::Dot) {
                let property = self.parse_identifier_name();
                base = Expression::new_static_member_expression(
                    self.end_span(start),
                    base,
                    property,
                    false,
                    self,
                );
            } else if self.eat(Kind::LBrack) {
                if !self.at(Kind::Str) && !self.cur_kind().is_number() {
                    return self.unexpected();
                }
                let property = self.parse_literal_expression();
                self.expect(Kind::RBrack);
                base = Expression::new_computed_member_expression(
                    self.end_span(start),
                    base,
                    property,
                    false,
                    self,
                );
            } else {
                break;
            }
        }
        if self.at(Kind::LCurly) {
            let properties = self.parse_flow_match_object(depth);
            return FlowMatchPattern::new_instance(self.end_span(start), base, properties, self);
        }
        match base {
            Expression::Identifier(id) => FlowMatchPattern::Identifier(id),
            Expression::StaticMemberExpression(member) => {
                FlowMatchPattern::StaticMemberExpression(member)
            }
            Expression::ComputedMemberExpression(member) => {
                FlowMatchPattern::ComputedMemberExpression(member)
            }
            _ => self.unexpected(),
        }
    }

    fn eat_flow_match_binding_kind(&mut self) -> Option<VariableDeclarationKind> {
        let kind = match self.cur_kind() {
            Kind::Const => VariableDeclarationKind::Const,
            Kind::Let => VariableDeclarationKind::Let,
            Kind::Var => VariableDeclarationKind::Var,
            _ => return None,
        };
        self.bump_any();
        Some(kind)
    }

    fn parse_flow_match_binding(&mut self) -> Option<ArenaBox<'a, FlowMatchBindingPattern<'a>>> {
        let start = self.cur_start();
        let kind = self.eat_flow_match_binding_kind()?;
        let id = self.parse_binding_identifier();
        Some(FlowMatchBindingPattern::boxed(
            self.end_span(start),
            kind,
            id,
            self,
        ))
    }

    fn parse_flow_match_object(&mut self, depth: u32) -> ArenaBox<'a, FlowMatchObjectPattern<'a>> {
        let start = self.cur_start();
        let (properties, rest) = self.parse_flow_match_items(Kind::RCurly, |p| {
            let start = p.cur_start();
            let (key, pattern, shorthand) = if let Some(binding) = p.parse_flow_match_binding() {
                let key = PropertyKey::new_static_identifier(binding.id.span, binding.id.name, p);
                (key, FlowMatchPattern::Binding(binding), true)
            } else {
                if !p.cur_kind().is_literal_property_name() {
                    return p.unexpected();
                }
                let key = p.parse_property_name();
                p.expect(Kind::Colon);
                (key, p.parse_flow_match_pattern(depth), false)
            };
            FlowMatchObjectPatternProperty::new(p.end_span(start), key, pattern, shorthand, p)
        });
        FlowMatchObjectPattern::boxed(self.end_span(start), properties, rest, self)
    }

    fn parse_flow_match_items<T>(
        &mut self,
        close: Kind,
        parse_item: impl Fn(&mut Self) -> T,
    ) -> (
        ArenaVec<'a, T>,
        Option<ArenaBox<'a, FlowMatchRestPattern<'a>>>,
    ) {
        let opening = self.cur_token().span();
        self.bump_any();
        let mut items = ArenaVec::new_in(self);
        let mut rest = None;
        while !self.at(close) && !self.has_fatal_error() {
            let start = self.cur_start();
            if self.eat(Kind::Dot3) {
                let argument = self.parse_flow_match_binding();
                rest = Some(FlowMatchRestPattern::boxed(
                    self.end_span(start),
                    argument,
                    self,
                ));
                break;
            }
            items.push(parse_item(self));
            if !self.eat(Kind::Comma) {
                break;
            }
        }
        self.expect_closing(close, opening);
        (items, rest)
    }
}
