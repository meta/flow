/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Flow components, hooks, and render types.

use flow_oxc_allocator::ArenaBox;
use flow_oxc_allocator::ArenaVec;
use flow_oxc_ast::ast::*;
use flow_oxc_span::Span;

use crate::Context;
use crate::ParserConfig as Config;
use crate::ParserImpl;
use crate::diagnostics;
use crate::js::FunctionKind;
use crate::lexer::Kind;
use crate::modifiers::Modifiers;

impl<'a, C: Config> ParserImpl<'a, C> {
    pub(crate) fn parse_flow_component(
        &mut self,
        span: Span,
        declare: bool,
        r#async: bool,
    ) -> Declaration<'a> {
        debug_assert!(self.source_type.is_flow() && self.cur_src() == "component");
        self.bump_any();
        let id = self.parse_binding_identifier();
        let ctx = (Context::In | Context::NewTarget).and_await(r#async);
        self.context(ctx, Context::Yield | Context::Await, |p| {
            let type_parameters = p.parse_ts_type_parameters_with_variance();
            let start = p.cur_start();
            let (items, rest) = p.parse_flow_react_params(
                Self::parse_flow_component_param,
                Self::parse_flow_component_rest,
            );
            let params = FlowComponentParameters::boxed(p.end_span(start), items, rest, p);
            let renders = p.parse_flow_renders_annotation();
            let ambient = declare
                || ((p.ctx.has_ambient() || p.options.flow_declaration_file)
                    && !p.at(Kind::LCurly));
            let body = if ambient {
                p.asi();
                None
            } else {
                Some(p.parse_function_body())
            };
            Declaration::FlowComponentDeclaration(FlowComponentDeclaration::boxed(
                p.end_span(span.start),
                id,
                type_parameters,
                params,
                renders,
                body,
                r#async,
                declare,
                p,
            ))
        })
    }

    pub(crate) fn parse_flow_hook(
        &mut self,
        span: Span,
        declare: bool,
        r#async: bool,
    ) -> Declaration<'a> {
        debug_assert!(self.source_type.is_flow() && self.cur_src() == "hook");
        self.bump_any();
        let id = self.parse_binding_identifier();
        if declare || self.ctx.has_ambient() {
            let signature = self.parse_flow_hook_signature(self.cur_start(), Kind::Colon);
            self.asi();
            return Declaration::FlowDeclareFunction(FlowDeclareFunction::boxed(
                self.end_span(span.start),
                id,
                signature,
                self,
            ));
        }

        let mut hook = self.parse_function(
            span.start,
            Some(id),
            r#async,
            None,
            FunctionKind::Declaration,
            FormalParameterKind::FormalParameter,
            &Modifiers::empty(),
        );
        hook.r#type = FunctionType::FlowHookDeclaration;
        Declaration::FunctionDeclaration(hook)
    }

    pub(crate) fn parse_flow_react_type(&mut self) -> TSType<'a> {
        debug_assert!(self.source_type.is_flow());
        let start = self.cur_start();
        match self.cur_src() {
            "component" => {
                self.bump_any();
                let type_parameters = self.parse_ts_type_parameters_with_variance();
                let (params, rest) = self.parse_flow_react_params(
                    Self::parse_flow_component_type_param,
                    Self::parse_flow_component_type_rest,
                );
                let renders = self.parse_flow_renders_annotation();
                TSType::new_flow_component_type(
                    self.end_span(start),
                    type_parameters,
                    params,
                    rest,
                    renders,
                    self,
                )
            }
            "hook" => {
                self.bump_any();
                TSType::FlowFunctionType(self.parse_flow_hook_signature(start, Kind::Arrow))
            }
            "renders" => TSType::FlowRendersType(self.parse_flow_renders()),
            _ => self.unexpected(),
        }
    }

    // A component may have a trailing comma even after a rest parameter. Its
    // declaration and type share the delimiters but build different rest nodes.
    fn parse_flow_react_params<P, R>(
        &mut self,
        param: fn(&mut Self) -> P,
        rest: fn(&mut Self, u32) -> ArenaBox<'a, R>,
    ) -> (ArenaVec<'a, P>, Option<ArenaBox<'a, R>>) {
        let opening = self.cur_token().span();
        self.expect(Kind::LParen);
        let mut items = ArenaVec::new_in(self);
        let mut tail = None;
        while !self.at(Kind::RParen) && !self.has_fatal_error() {
            let start = self.cur_start();
            if self.eat(Kind::Dot3) {
                tail = Some(rest(self, start));
                self.bump(Kind::Comma);
                if !self.at(Kind::RParen) && !self.has_fatal_error() {
                    self.set_fatal_error(diagnostics::rest_parameter_last(self.end_span(start)));
                }
                break;
            }
            items.push(param(self));
            if !self.eat(Kind::Comma) {
                break;
            }
        }
        self.expect_closing(Kind::RParen, opening);
        (items, tail)
    }

    fn parse_flow_component_name(&mut self) -> FlowComponentParameterName<'a> {
        if self.at(Kind::Str) {
            let literal = self.parse_literal_string();
            FlowComponentParameterName::StringLiteral(self.alloc(literal))
        } else {
            let id = self.parse_identifier_name();
            FlowComponentParameterName::Identifier(self.alloc(id))
        }
    }

    fn parse_flow_component_param(&mut self) -> FlowComponentParameter<'a> {
        let start = self.cur_start();
        let kind = self.cur_kind();
        let name = self.parse_flow_component_name();
        let shorthand = !self.eat(Kind::As);
        let local = if shorthand {
            let FlowComponentParameterName::Identifier(id) = &name else {
                return self.unexpected();
            };
            if !kind.is_binding_identifier() {
                return self.fatal_error(diagnostics::identifier_reserved_word(
                    id.span,
                    kind.to_str(),
                ));
            }
            self.check_identifier_with_span(kind, self.ctx, id.span);
            BindingPattern::new_binding_identifier(id.span, id.name, self)
        } else {
            self.parse_binding_pattern()
        };
        let optional = self.eat(Kind::Question);
        let type_annotation = self.parse_ts_type_annotation();
        let initializer = self
            .eat(Kind::Eq)
            .then(|| self.parse_assignment_expression_or_higher());
        FlowComponentParameter::new(
            self.end_span(start),
            name,
            local,
            type_annotation,
            optional,
            initializer,
            shorthand,
            self,
        )
    }

    fn parse_flow_component_rest(
        &mut self,
        start: u32,
    ) -> ArenaBox<'a, FlowComponentRestParameter<'a>> {
        let argument = self.parse_binding_pattern();
        let optional = self.eat(Kind::Question);
        let type_annotation = self.parse_ts_type_annotation();
        FlowComponentRestParameter::boxed(
            self.end_span(start),
            argument,
            type_annotation,
            optional,
            self,
        )
    }

    fn parse_flow_component_type_param(&mut self) -> FlowComponentTypeParameter<'a> {
        let start = self.cur_start();
        let name = self.parse_flow_component_name();
        let optional = self.eat(Kind::Question);
        self.expect(Kind::Colon);
        let ty = self.parse_ts_type();
        FlowComponentTypeParameter::new(self.end_span(start), name, ty, optional, self)
    }

    fn parse_flow_component_type_rest(
        &mut self,
        start: u32,
    ) -> ArenaBox<'a, FlowComponentTypeRestParameter<'a>> {
        // `...props: Props` and `...Props` have different syntax trees.
        let (argument, optional) = if self.cur_kind().is_identifier_name()
            && matches!(self.lexer.peek_token().kind(), Kind::Question | Kind::Colon)
        {
            let argument = self.parse_identifier_name();
            let optional = self.eat(Kind::Question);
            self.expect(Kind::Colon);
            (Some(argument), optional)
        } else {
            (None, false)
        };
        let ty = self.parse_ts_type();
        FlowComponentTypeRestParameter::boxed(self.end_span(start), argument, ty, optional, self)
    }

    fn parse_flow_hook_signature(
        &mut self,
        start: u32,
        separator: Kind,
    ) -> ArenaBox<'a, FlowFunctionType<'a>> {
        let type_parameters = self.parse_ts_type_parameters();
        let (params, rest) =
            self.parse_flow_react_params(Self::parse_flow_hook_type_param, |p, _| {
                let param = p.parse_flow_hook_type_param();
                p.alloc(param)
            });
        self.expect(separator);
        let return_type =
            self.context_remove(Context::DisallowConditionalTypes, Self::parse_ts_type);
        FlowFunctionType::boxed(
            self.end_span(start),
            type_parameters,
            None,
            params,
            rest,
            return_type,
            true,
            self,
        )
    }

    fn parse_flow_hook_type_param(&mut self) -> FlowFunctionTypeParameter<'a> {
        let start = self.cur_start();
        let name = self.parse_identifier_name();
        let optional = self.eat(Kind::Question);
        self.expect(Kind::Colon);
        let ty = self.parse_ts_type();
        FlowFunctionTypeParameter::new(self.end_span(start), Some(name), ty, optional, self)
    }

    fn parse_flow_renders_annotation(&mut self) -> Option<ArenaBox<'a, FlowRendersType<'a>>> {
        (self.cur_src() == "renders").then(|| self.parse_flow_renders())
    }

    fn parse_flow_renders(&mut self) -> ArenaBox<'a, FlowRendersType<'a>> {
        let start = self.cur_start();
        self.bump_any();
        // Only an adjacent suffix belongs to the operator: `renders ?T`
        // renders a nullable type, whereas `renders? T` uses the maybe operator.
        let suffix = self.cur_start();
        let adjacent = suffix == self.prev_token_end;
        let nullable = adjacent && self.eat(Kind::Question2);
        let operator = if nullable || (adjacent && self.eat(Kind::Question)) {
            FlowRendersOperator::Maybe
        } else if adjacent && self.eat(Kind::Star) {
            FlowRendersOperator::Star
        } else {
            FlowRendersOperator::Normal
        };
        let mut ty = self.parse_type_operator_or_higher();
        if nullable {
            // In `renders??T`, the second `?` starts the operand.
            ty = TSType::new_flow_nullable_type(self.end_span(suffix + 1), ty, self);
        }
        FlowRendersType::boxed(self.end_span(start), operator, ty, self)
    }
}
