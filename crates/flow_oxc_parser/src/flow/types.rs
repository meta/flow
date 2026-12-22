/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Flow extensions to the TypeScript type grammar.

use flow_oxc_allocator::ArenaVec;
use flow_oxc_ast::ast::*;
use flow_oxc_span::Span;

use crate::ParserConfig as Config;
use crate::ParserImpl;
use crate::lexer::Kind;

impl<'a, C: Config> ParserImpl<'a, C> {
    pub(crate) fn parse_flow_nullable_type(&mut self) -> TSType<'a> {
        let start = self.cur_start();
        let double = self.at(Kind::Question2);
        self.bump_any();
        // Unlike JSDoc `?`, Flow `?` binds more tightly than `&` and `|`,
        // while still wrapping unparenthesized function types like `?(a: T) => U`.
        let mut ty = if self.is_start_of_function_type_or_constructor_type() {
            self.parse_function_or_constructor_type()
        } else {
            self.parse_type_operator_or_higher()
        };
        if double {
            // The lexer produced one `??` token, but both prefixes have their own span.
            ty = TSType::new_flow_nullable_type(self.end_span(start + 1), ty, self);
        }
        TSType::new_flow_nullable_type(self.end_span(start), ty, self)
    }

    // Keep the plain accesses after `?.` in the same chain. A parenthesized type
    // gets its own postfix parse, even if the AST drops the parentheses.
    pub(crate) fn parse_flow_optional_indexed_access_chain(
        &mut self,
        start: u32,
        mut object: TSType<'a>,
    ) -> TSType<'a> {
        self.bump_any(); // `?.`
        let mut optional = true;
        loop {
            self.expect(Kind::LBrack);
            let index = self.parse_ts_type();
            self.expect(Kind::RBrack);
            object = TSType::new_flow_optional_indexed_access_type(
                self.end_span(start),
                object,
                index,
                optional,
                self,
            );
            if !self.at(Kind::LBrack)
                || self.cur_token().is_on_new_line()
                || self.lexer.peek_token().kind() == Kind::RBrack
                || self.has_fatal_error()
            {
                return object;
            }
            optional = false;
        }
    }

    pub(crate) fn is_start_of_flow_react_type(&mut self) -> bool {
        match self.cur_src() {
            "component" | "hook" => {
                matches!(self.lexer.peek_token().kind(), Kind::LAngle | Kind::LParen)
            }
            "renders" => self.lookahead(|p| {
                p.bump_any();
                // `renders | T`, `renders & T` and `renders<T>` use the ordinary name.
                !matches!(
                    p.cur_kind(),
                    Kind::Pipe | Kind::Amp | Kind::LAngle | Kind::Dot3
                ) && p.is_start_of_type()
            }),
            _ => false,
        }
    }

    pub(crate) fn eat_flow_implies(&mut self) -> bool {
        if self.at(Kind::Ident)
            && self.cur_src() == "implies"
            && self.lookahead(|p| {
                p.bump_any();
                if !p.cur_kind().is_identifier_name() || p.cur_token().is_on_new_line() {
                    return false;
                }
                let next = p.lexer.peek_token();
                next.kind() == Kind::Is && !next.is_on_new_line()
            })
        {
            self.bump_any();
            return true;
        }
        false
    }

    pub(crate) fn parse_flow_interface_type(&mut self) -> TSType<'a> {
        let start = self.cur_start();
        self.bump_any(); // `interface`
        let extends = if self.at(Kind::Extends) {
            self.parse_ts_interface_extends_clause()
        } else {
            ArenaVec::new_in(self)
        };
        let body = self.parse_ts_interface_body();
        TSType::new_flow_interface_type(self.end_span(start), extends, body, self)
    }

    pub(crate) fn parse_flow_object_type(&mut self, opening: Span) -> TSType<'a> {
        let mut members = ArenaVec::new_in(self);
        let mut inexact = false;
        while !self.at(Kind::RCurly) && !self.has_fatal_error() {
            let start = self.cur_start();
            if self.eat(Kind::Dot3) {
                if matches!(
                    self.cur_kind(),
                    Kind::RCurly | Kind::Comma | Kind::Semicolon
                ) {
                    inexact = true;
                    self.parse_type_member_semicolon();
                    break;
                }
                let argument = self.parse_ts_type();
                members.push(TSSignature::new_flow_object_type_spread_property(
                    self.end_span(start),
                    argument,
                    self,
                ));
                self.parse_type_member_semicolon();
            } else {
                members.push(self.parse_ts_type_signature());
            }
        }
        self.expect_closing(Kind::RCurly, opening);
        let span = self.end_span(opening.start);
        if inexact {
            TSType::new_flow_object_type(span, false, true, members, self)
        } else {
            TSType::new_ts_type_literal(span, members, self)
        }
    }

    pub(crate) fn at_flow_writeonly(&self) -> bool {
        self.source_type.is_flow() && self.at(Kind::Ident) && self.cur_src() == "writeonly"
    }

    pub(crate) fn try_parse_flow_type_signature(&mut self) -> Option<TSSignature<'a>> {
        let start = self.cur_start();
        let writeonly = self.at_flow_writeonly() && {
            let next = self.lexer.peek_token();
            !next.is_on_new_line()
                && (next.kind().is_literal_property_name() || next.kind() == Kind::LBrack)
        };
        if writeonly {
            self.bump_any();
        }
        // Do not silently reinterpret an unsupported internal slot as a computed array key.
        if matches!(self.cur_kind(), Kind::LBrack | Kind::Readonly)
            && self.lexer.peek_token().kind() == Kind::LBrack
            && self.lookahead(|p| {
                p.bump(Kind::Readonly);
                p.bump_any();
                if !p.eat(Kind::LBrack) || !p.cur_kind().is_identifier_name() {
                    return false;
                }
                p.bump_any();
                p.eat(Kind::RBrack) && p.at(Kind::RBrack)
            })
        {
            return Some(self.unexpected());
        }
        if !writeonly {
            return None;
        }
        if self.eat(Kind::LBrack) {
            let id = if self.cur_kind().is_identifier_name()
                && self.lexer.peek_token().kind() == Kind::Colon
            {
                let id = self.parse_known_identifier_name();
                self.bump_any(); // `:`
                Some(id)
            } else {
                None
            };
            let key = self.parse_ts_type();
            self.expect(Kind::RBrack);
            let optional = self.eat(Kind::Question);
            self.expect(Kind::Colon);
            let value = self.parse_ts_type();
            self.parse_type_member_semicolon();
            return Some(TSSignature::FlowObjectTypeIndexer(
                FlowObjectTypeIndexer::boxed(
                    self.end_span(start),
                    id,
                    key,
                    value,
                    optional,
                    false,
                    false,
                    true,
                    self,
                ),
            ));
        }
        let key = self.parse_property_name();
        let computed = key.is_computed();
        let optional = self.eat(Kind::Question);
        self.expect(Kind::Colon);
        let value = self.parse_ts_type();
        self.parse_type_member_semicolon();
        Some(TSSignature::new_flow_object_type_property(
            self.end_span(start),
            key,
            computed,
            Some(value),
            FlowObjectTypePropertyKind::Init,
            optional,
            false,
            false,
            false,
            false,
            true,
            false,
            false,
            None,
            self,
        ))
    }

    pub(crate) fn parse_flow_tuple_type(
        &mut self,
        opening: Span,
        mut parse_element: impl FnMut(&mut Self) -> TSTupleElement<'a>,
    ) -> TSType<'a> {
        let mut elements = ArenaVec::new_in(self);
        let mut inexact = false;
        while !self.at(Kind::RBrack) && !self.has_fatal_error() {
            if self.at(Kind::Dot3)
                && matches!(self.lexer.peek_token().kind(), Kind::RBrack | Kind::Comma)
            {
                self.bump_any();
                self.bump(Kind::Comma);
                inexact = true;
                break;
            }
            let start = self.cur_start();
            let readonly = self.at(Kind::Readonly);
            let writeonly = self.at_flow_writeonly();
            // `readonly T[]` is an ordinary type, and `readonly:` is a label.
            let modified = (readonly || writeonly)
                && self.lookahead(|p| {
                    p.bump_any();
                    if !p.cur_kind().is_identifier_name() {
                        return false;
                    }
                    p.bump_any();
                    p.bump(Kind::Question);
                    p.at(Kind::Colon)
                });
            if modified {
                self.bump_any();
            }
            let mut element = parse_element(self);
            if modified && let TSTupleElement::TSNamedTupleMember(member) = &mut element {
                member.span.start = start;
                member.readonly = readonly;
                member.writeonly = writeonly;
            }
            elements.push(element);
            if !self.eat(Kind::Comma) {
                break;
            }
        }
        self.expect_closing(Kind::RBrack, opening);
        let mut tuple = TSTupleType::boxed(self.end_span(opening.start), elements, self);
        tuple.inexact = inexact;
        TSType::TSTupleType(tuple)
    }
}

#[cfg(test)]
mod tests {
    use flow_oxc_allocator::Allocator;
    use flow_oxc_span::SourceType;

    use crate::Parser;

    #[test]
    fn flow_mapped_type_trailing_comma() {
        let allocator = Allocator::default();
        let flow = SourceType::mjs().with_flow(true);
        for source in [
            "type A = {[K in keyof O]: T,};",
            "type B = {[K in keyof O]: T;};",
            "type C = {[K in keyof O]: T};",
            "type D = {readonly [K in keyof O]?: T,};",
            "type E = {writeonly [K in keyof O]: T,};",
            "type F = {+readonly [K in keyof O]: T,};",
            "type G = {-readonly [K in keyof O]: T,};",
            "type H = {\n  [K in keyof O]: T, // comment\n};",
        ] {
            let ret = Parser::new(&allocator, source, flow).parse();
            assert!(
                ret.diagnostics.is_empty(),
                "expected no errors for {source}, got: {:?}",
                ret.diagnostics
            );
        }

        for invalid_flow in [
            "type Bad1 = {[K in keyof O]: T,;};",
            "type Bad2 = {[K in keyof O]: T;,};",
            "type Bad3 = {[K in keyof O]: T,,};",
        ] {
            let ret = Parser::new(&allocator, invalid_flow, flow).parse();
            assert!(
                !ret.diagnostics.is_empty(),
                "expected parse error for {invalid_flow}"
            );
        }

        let ts = SourceType::ts();
        let ret = Parser::new(&allocator, "type TsBad = {[K in keyof O]: T,};", ts).parse();
        assert!(
            !ret.diagnostics.is_empty(),
            "TypeScript mapped type should still reject trailing comma"
        );
    }
}
