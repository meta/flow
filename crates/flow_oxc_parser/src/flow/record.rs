/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Flow `record` declarations and record expressions.

use flow_oxc_allocator::ArenaBox;
use flow_oxc_allocator::ArenaVec;
use flow_oxc_ast::ast::*;
use flow_oxc_span::GetSpan;
use flow_oxc_span::Span;

use crate::Context;
use crate::ParserConfig as Config;
use crate::ParserImpl;
use crate::diagnostics;
use crate::js::FunctionKind;
use crate::lexer::Kind;

impl<'a, C: Config> ParserImpl<'a, C> {
    /// Whether `lhs` followed by `{` on the same line begins a Flow record expression.
    pub(crate) fn can_start_flow_record_expression(&self, lhs: &Expression<'a>) -> bool {
        if !self.source_type.is_flow()
            || self.ctx.has_disallow_record()
            || self.cur_token().is_on_new_line()
        {
            return false;
        }
        Self::is_flow_record_constructor(lhs)
    }

    pub(crate) fn is_flow_record_constructor(lhs: &Expression<'a>) -> bool {
        match lhs {
            Expression::Identifier(id) => {
                !id.name.is_empty() && !id.name.as_bytes()[0].is_ascii_lowercase()
            }
            Expression::StaticMemberExpression(_) | Expression::ComputedMemberExpression(_) => true,
            _ => false,
        }
    }

    /// Parse a Flow `record` declaration:
    /// ```js
    /// record Foo<T> implements I {
    ///   a: T,
    ///   b: number = 0,
    ///   static c: string = '',
    ///   method(): T { return this.a; }
    /// }
    /// ```
    pub(crate) fn parse_flow_record(&mut self, start: u32) -> Declaration<'a> {
        debug_assert!(self.source_type.is_flow() && self.cur_src() == "record");
        self.bump_any(); // `record`
        let id = self.parse_binding_identifier();
        let type_parameters = self.parse_ts_type_parameters_with_variance();

        if self.at(Kind::Extends) {
            let extends_span = self.cur_token().span();
            self.error(diagnostics::flow_record_extends(extends_span));
            let _ = self.parse_class_extends_clause();
        }

        // Invalid infix `=` (`record R = { ... }`): consume without a parse error so the
        // Flow checker can report `record-invalid-syntax` and offer a quickfix.
        let _ = self.eat(Kind::Eq);

        let implements = if self.at(Kind::Implements) {
            self.parse_ts_implements_clause()
        } else {
            ArenaVec::new_in(self)
        };

        let body = self.parse_flow_record_body();
        Declaration::ClassDeclaration(Class::boxed(
            self.end_span(start),
            ClassType::FlowRecordDeclaration,
            ArenaVec::new_in(self),
            Some(id),
            type_parameters,
            None,
            implements,
            body,
            false,
            false,
            self,
        ))
    }

    fn parse_flow_record_body(&mut self) -> ArenaBox<'a, ClassBody<'a>> {
        let start = self.cur_start();
        let opening_span = self.cur_token().span();
        self.expect(Kind::LCurly);
        let mut elements = ArenaVec::new_in(self);
        while !self.at(Kind::RCurly) && !self.at(Kind::Eof) && !self.has_fatal_error() {
            if let Some(el) = self.parse_flow_record_element() {
                elements.push(el);
            }
        }
        self.expect_closing(Kind::RCurly, opening_span);
        ClassBody::boxed(self.end_span(start), elements, self)
    }

    /// Whether the current contextual modifier (`static`, `async`, `readonly`, `writeonly`)
    /// is acting as a modifier rather than as the record property/method name itself.
    fn record_modifier_allows_next(&mut self) -> bool {
        let next = self.lexer.peek_token();
        !matches!(
            next.kind(),
            Kind::Colon
                | Kind::Question
                | Kind::LAngle
                | Kind::LParen
                | Kind::Comma
                | Kind::Semicolon
                | Kind::Eq
                | Kind::RCurly
                | Kind::Eof
        )
    }

    fn parse_flow_record_element(&mut self) -> Option<ClassElement<'a>> {
        let elem_start = self.cur_start();

        let is_static = self.at(Kind::Static) && self.record_modifier_allows_next();
        if is_static {
            self.bump_any();
        }

        let is_async = self.at(Kind::Async)
            && !self.lexer.peek_token().is_on_new_line()
            && self.record_modifier_allows_next();
        if is_async {
            self.bump_any();
        }

        let mut generator = self.eat(Kind::Star).then_some(self.prev_token_end - 1);

        let mut readonly = false;
        let mut writeonly = false;
        if !is_async && generator.is_none() {
            if self.at(Kind::Plus) {
                readonly = true;
                self.bump_any();
            } else if self.at(Kind::Minus) {
                writeonly = true;
                self.bump_any();
            } else if self.at(Kind::Readonly) && self.record_modifier_allows_next() {
                readonly = true;
                self.bump_any();
            } else if self.at_flow_writeonly() && self.record_modifier_allows_next() {
                writeonly = true;
                self.bump_any();
            }
            if generator.is_none() && (readonly || writeonly) {
                generator = self.eat(Kind::Star).then_some(self.prev_token_end - 1);
            }
        }

        let computed = self.at(Kind::LBrack);
        let key = if self.at(Kind::PrivateIdentifier) {
            let private_ident = self.parse_private_identifier();
            self.error(diagnostics::flow_record_private_element(private_ident.span));
            PropertyKey::PrivateIdentifier(self.alloc(private_ident))
        } else if computed {
            let expr = self.parse_computed_property_name();
            self.error(diagnostics::flow_record_computed_property(expr.span()));
            PropertyKey::from(expr)
        } else {
            self.parse_property_name()
        };

        let check_invalid_name = |p: &mut Self, key: &PropertyKey<'a>| {
            let name_and_span = match key {
                PropertyKey::StaticIdentifier(id) => Some((id.name.as_str(), id.span)),
                PropertyKey::StaticStringLiteral(s) => s.value.as_str().map(|v| (v, s.span)),
                _ => None,
            };
            if let Some((name, span)) = name_and_span {
                if name == "constructor" {
                    p.error(diagnostics::flow_record_invalid_property_name(
                        "constructor",
                        span,
                    ));
                } else if is_static && name == "prototype" {
                    p.error(diagnostics::flow_record_invalid_property_name(
                        "prototype",
                        span,
                    ));
                }
            }
        };

        let optional = self.eat(Kind::Question);

        if self.at(Kind::Colon) && !is_async && generator.is_none() {
            check_invalid_name(self, &key);
            let type_annotation = self.parse_ts_type_annotation();
            let value = if is_static {
                self.expect(Kind::Eq);
                Some(self.context(
                    Context::In | Context::NewTarget,
                    Context::Yield | Context::Await | Context::TopLevel | Context::DisallowRecord,
                    Self::parse_assignment_expression_or_higher,
                ))
            } else if self.eat(Kind::Eq) {
                Some(self.context(
                    Context::In | Context::NewTarget,
                    Context::Yield | Context::Await | Context::TopLevel | Context::DisallowRecord,
                    Self::parse_assignment_expression_or_higher,
                ))
            } else {
                None
            };
            self.consume_flow_record_property_separator();
            let computed = key.is_computed();
            let mut prop = PropertyDefinition::boxed(
                self.end_span(elem_start),
                PropertyDefinitionType::PropertyDefinition,
                ArenaVec::new_in(self),
                key,
                type_annotation,
                value,
                is_static,
                computed,
                false,
                optional,
                false,
                readonly,
                None,
                self,
            );
            prop.writeonly = writeonly;
            return Some(ClassElement::PropertyDefinition(prop));
        }

        if self.at(Kind::Comma) || self.at(Kind::Semicolon) {
            self.error(diagnostics::flow_record_property_annotation_required(
                key.span(),
            ));
            self.consume_flow_record_property_separator();
            return None;
        }

        if self.at(Kind::Eq) {
            self.error(diagnostics::flow_record_property_annotation_required(
                key.span(),
            ));
            self.bump_any();
            let _ = self.context(
                Context::In | Context::NewTarget,
                Context::Yield | Context::Await | Context::TopLevel | Context::DisallowRecord,
                Self::parse_assignment_expression_or_higher,
            );
            self.consume_flow_record_property_separator();
            return None;
        }

        check_invalid_name(self, &key);
        let value = self.parse_method(is_async, generator, FunctionKind::ClassMethod);
        if value.body.is_none() {
            self.error(diagnostics::expect_function_body(value.span));
        }
        let computed = key.is_computed();
        Some(ClassElement::MethodDefinition(MethodDefinition::boxed(
            self.end_span(elem_start),
            MethodDefinitionType::MethodDefinition,
            ArenaVec::new_in(self),
            key,
            value,
            MethodDefinitionKind::Method,
            is_static,
            computed,
            optional,
            None,
            self,
        )))
    }

    fn consume_flow_record_property_separator(&mut self) {
        match self.cur_kind() {
            Kind::RCurly | Kind::Eof => {}
            Kind::Comma | Kind::Semicolon => {
                self.bump_any();
            }
            _ => {
                self.expect(Kind::Comma);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use flow_oxc_allocator::Allocator;
    use flow_oxc_ast::ast::ClassType;
    use flow_oxc_ast::ast::Declaration;
    use flow_oxc_ast::ast::ExportDefaultDeclarationKind;
    use flow_oxc_ast::ast::Expression;
    use flow_oxc_ast::ast::Statement;
    use flow_oxc_span::SourceType;

    use crate::Parser;

    #[test]
    fn flow_record_declarations_and_expressions() {
        let allocator = Allocator::default();
        let flow = SourceType::mjs().with_flow(true);
        for source in [
            "record R {}",
            "record R { a: number, b: string = '' }",
            "record R<T> implements I { a: T, static zero: number = 0, double(): number { return 1; } }",
            "record R { static: string, async: number, static(): number { return 0; } async(): string { return ''; } static async: number = 1, static async(): boolean { return true; } }",
            "record R { 42: number, 'foo': string, class: boolean, 10n: number }",
            "export record RNamed { a: number }",
            "export default record RDefault { a: number }",
            "const x = R { a: 1, b: 's' };",
            "R { a: 1 };",
            "R {};",
            "Mod.R { a: 1 };",
            "const y = R<number> { a: 1 };",
            "const z = Mod.R<number, string> { a: 1, ...other };",
            "const w = R { a };",
            "class C extends Base {}",
            "class D extends Base<number> {}",
            "class E extends Mod.Base {}",
            "const record = 1; record(x); record.a;",
            "export default record;",
        ] {
            let ret = Parser::new(&allocator, source, flow).parse();
            assert!(
                ret.diagnostics.is_empty(),
                "expected no errors for `{source}`, got: {:?}",
                ret.diagnostics
            );
        }

        let ret = Parser::new(&allocator, "record R { a: number }", flow).parse();
        assert!(matches!(
            &ret.program.body[0],
            Statement::ClassDeclaration(c) if c.r#type == ClassType::FlowRecordDeclaration
        ));

        let ret = Parser::new(&allocator, "export default record R { a: number }", flow).parse();
        assert!(matches!(
            &ret.program.body[0],
            Statement::ExportDefaultDeclaration(ed)
                if matches!(&ed.declaration, ExportDefaultDeclarationKind::ClassDeclaration(c) if c.r#type == ClassType::FlowRecordDeclaration)
        ));

        let ret = Parser::new(&allocator, "export record R { a: number }", flow).parse();
        assert!(matches!(
            &ret.program.body[0],
            Statement::ExportDeclaration(ed)
                if matches!(&ed.declaration, Declaration::ClassDeclaration(c) if c.r#type == ClassType::FlowRecordDeclaration)
        ));

        let ret = Parser::new(&allocator, "const x = R<number> { a: 1 };", flow).parse();
        let Statement::VariableDeclaration(vd) = &ret.program.body[0] else {
            panic!("expected VariableDeclaration");
        };
        assert!(matches!(
            vd.declarations[0].init.as_ref(),
            Some(Expression::FlowRecordExpression(r)) if r.type_arguments.is_some()
        ));
    }

    #[test]
    fn flow_record_not_parsed_in_ts_or_after_newline() {
        let allocator = Allocator::default();
        let flow = SourceType::mjs().with_flow(true);
        // Newline before `{` separates expression statement and block statement.
        let ret = Parser::new(&allocator, "R\n{ a: 1 }", flow).parse();
        assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
        assert_eq!(ret.program.body.len(), 2);

        // Lowercase identifier does not start a record expression.
        let ret = Parser::new(&allocator, "foo { a: 1 }", flow).parse();
        assert!(!ret.diagnostics.is_empty());

        // TypeScript mode does not parse Flow `record` declarations.
        let ts = SourceType::ts();
        let ret = Parser::new(&allocator, "record R {}", ts).parse();
        assert!(!ret.diagnostics.is_empty());
    }
}
