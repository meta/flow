/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Lowering of JavaScript/Flow expressions into stock `oxc_ast`, stripping type
//! casts, type assertions, and generic type arguments.

use flow_oxc_ast::ast as flow_ast;
use flow_oxc_span::GetSpan;
use oxc_allocator::Box as ArenaBox;
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast as oxc;

use crate::Lowerer;
use crate::LoweringError;
use crate::convert;

impl<'a, 'b> Lowerer<'a, 'b> {
    pub fn lower_expression(&mut self, expr: &flow_ast::Expression<'_>) -> oxc::Expression<'b> {
        match expr {
            flow_ast::Expression::BooleanLiteral(b) => oxc::Expression::BooleanLiteral(
                ArenaBox::new_in(convert::convert_boolean_literal(b, self), self),
            ),
            flow_ast::Expression::NullLiteral(n) => oxc::Expression::NullLiteral(ArenaBox::new_in(
                convert::convert_null_literal(n, self),
                self,
            )),
            flow_ast::Expression::NumericLiteral(n) => oxc::Expression::NumericLiteral(
                ArenaBox::new_in(convert::convert_numeric_literal(n, self), self),
            ),
            flow_ast::Expression::BigIntLiteral(b) => oxc::Expression::BigIntLiteral(
                ArenaBox::new_in(convert::convert_bigint_literal(b, self), self),
            ),
            flow_ast::Expression::RegExpLiteral(r) => oxc::Expression::RegExpLiteral(
                ArenaBox::new_in(convert::convert_regexp_literal(r, self), self),
            ),
            flow_ast::Expression::StringLiteral(s) => oxc::Expression::StringLiteral(
                ArenaBox::new_in(convert::convert_string_literal(s, self), self),
            ),
            flow_ast::Expression::TemplateLiteral(t) => {
                let lowered = self.lower_template_literal(t);
                oxc::Expression::TemplateLiteral(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Expression::Identifier(id) => {
                self.gen_id.add_usage(id.name.as_str());
                oxc::Expression::Identifier(ArenaBox::new_in(
                    convert::convert_identifier_reference(id, self),
                    self,
                ))
            }
            flow_ast::Expression::ImportMeta(m) => oxc::Expression::ImportMeta(
                oxc::ImportMeta::boxed(convert::convert_span(m.span), self),
            ),
            flow_ast::Expression::NewTarget(n) => oxc::Expression::NewTarget(
                oxc::NewTarget::boxed(convert::convert_span(n.span), self),
            ),
            flow_ast::Expression::Super(s) => {
                oxc::Expression::Super(oxc::Super::boxed(convert::convert_span(s.span), self))
            }
            flow_ast::Expression::ArrayExpression(arr) => {
                let mut elements = ArenaVec::with_capacity_in(arr.elements.len(), self);
                for el in &arr.elements {
                    let lowered = match el {
                        flow_ast::ArrayExpressionElement::SpreadElement(sp) => {
                            let s = self.lower_spread_element(sp);
                            oxc::ArrayExpressionElement::SpreadElement(ArenaBox::new_in(s, self))
                        }
                        flow_ast::ArrayExpressionElement::Elision(el) => {
                            oxc::ArrayExpressionElement::Elision(oxc::Elision::boxed(
                                convert::convert_span(el.span),
                                self,
                            ))
                        }
                        other => match other.as_expression() {
                            Some(e) => oxc::ArrayExpressionElement::from(self.lower_expression(e)),
                            None => oxc::ArrayExpressionElement::Elision(oxc::Elision::boxed(
                                convert::convert_span(other.span()),
                                self,
                            )),
                        },
                    };
                    elements.push(lowered);
                }
                oxc::Expression::ArrayExpression(oxc::ArrayExpression::boxed(
                    convert::convert_span(arr.span),
                    elements,
                    self,
                ))
            }
            flow_ast::Expression::ArrowFunctionExpression(arrow) => {
                let params = ArenaBox::new_in(self.lower_formal_parameters(&arrow.params), self);
                let body = match &arrow.body {
                    flow_ast::ArrowFunctionBody::FunctionBody(fb) => {
                        let lowered = self.lower_function_body(fb);
                        oxc::ArrowFunctionBody::FunctionBody(ArenaBox::new_in(lowered, self))
                    }
                    other => match other.as_expression() {
                        Some(e) => oxc::ArrowFunctionBody::from(self.lower_expression(e)),
                        None => oxc::ArrowFunctionBody::FunctionBody(oxc::FunctionBody::boxed(
                            convert::convert_span(arrow.span),
                            ArenaVec::new_in(self),
                            ArenaVec::new_in(self),
                            self,
                        )),
                    },
                };
                let mut af = oxc::ArrowFunctionExpression::new(
                    convert::convert_span(arrow.span),
                    arrow.r#async,
                    None,
                    params,
                    None,
                    body,
                    self,
                );
                af.pure = arrow.pure;
                af.pife = arrow.pife;
                oxc::Expression::ArrowFunctionExpression(ArenaBox::new_in(af, self))
            }
            flow_ast::Expression::AssignmentExpression(a) => {
                let left = self.lower_assignment_target(&a.left);
                let right = self.lower_expression(&a.right);
                oxc::Expression::AssignmentExpression(oxc::AssignmentExpression::boxed(
                    convert::convert_span(a.span),
                    convert::convert_assignment_op(a.operator),
                    left,
                    right,
                    self,
                ))
            }
            flow_ast::Expression::AwaitExpression(a) => {
                let arg = self.lower_expression(&a.argument);
                oxc::Expression::AwaitExpression(oxc::AwaitExpression::boxed(
                    convert::convert_span(a.span),
                    arg,
                    self,
                ))
            }
            flow_ast::Expression::BinaryExpression(b) => {
                let left = self.lower_expression(&b.left);
                let right = self.lower_expression(&b.right);
                oxc::Expression::BinaryExpression(oxc::BinaryExpression::boxed(
                    convert::convert_span(b.span),
                    left,
                    convert::convert_binary_op(b.operator),
                    right,
                    self,
                ))
            }
            flow_ast::Expression::CallExpression(c) => {
                let lowered = self.lower_call_expression(c);
                oxc::Expression::CallExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Expression::ChainExpression(c) => {
                let lowered = self.lower_chain_element_to_expr(&c.expression);
                match lowered {
                    oxc::Expression::CallExpression(call) => {
                        oxc::Expression::ChainExpression(oxc::ChainExpression::boxed(
                            convert::convert_span(c.span),
                            oxc::ChainElement::CallExpression(call),
                            self,
                        ))
                    }
                    oxc::Expression::ComputedMemberExpression(m) => {
                        oxc::Expression::ChainExpression(oxc::ChainExpression::boxed(
                            convert::convert_span(c.span),
                            oxc::ChainElement::ComputedMemberExpression(m),
                            self,
                        ))
                    }
                    oxc::Expression::StaticMemberExpression(m) => {
                        oxc::Expression::ChainExpression(oxc::ChainExpression::boxed(
                            convert::convert_span(c.span),
                            oxc::ChainElement::StaticMemberExpression(m),
                            self,
                        ))
                    }
                    oxc::Expression::PrivateFieldExpression(p) => {
                        oxc::Expression::ChainExpression(oxc::ChainExpression::boxed(
                            convert::convert_span(c.span),
                            oxc::ChainElement::PrivateFieldExpression(p),
                            self,
                        ))
                    }
                    other => other,
                }
            }
            flow_ast::Expression::ClassExpression(c) => {
                let lowered = self.lower_class(c);
                oxc::Expression::ClassExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Expression::ConditionalExpression(c) => {
                let test = self.lower_expression(&c.test);
                let consequent = self.lower_expression(&c.consequent);
                let alternate = self.lower_expression(&c.alternate);
                oxc::Expression::ConditionalExpression(oxc::ConditionalExpression::boxed(
                    convert::convert_span(c.span),
                    test,
                    consequent,
                    alternate,
                    self,
                ))
            }
            flow_ast::Expression::FunctionExpression(f) => {
                let lowered = self.lower_function(f);
                oxc::Expression::FunctionExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Expression::ImportExpression(imp) => {
                let source = self.lower_expression(&imp.source);
                let options = imp.options.as_ref().map(|e| self.lower_expression(e));
                oxc::Expression::ImportExpression(oxc::ImportExpression::boxed(
                    convert::convert_span(imp.span),
                    source,
                    options,
                    imp.phase.map(convert::convert_import_phase),
                    self,
                ))
            }
            flow_ast::Expression::LogicalExpression(l) => {
                let left = self.lower_expression(&l.left);
                let right = self.lower_expression(&l.right);
                oxc::Expression::LogicalExpression(oxc::LogicalExpression::boxed(
                    convert::convert_span(l.span),
                    left,
                    convert::convert_logical_op(l.operator),
                    right,
                    self,
                ))
            }
            flow_ast::Expression::NewExpression(n) => {
                let callee = self.lower_expression(&n.callee);
                let arguments = self.lower_arguments(&n.arguments);
                let mut ne = oxc::NewExpression::new(
                    convert::convert_span(n.span),
                    callee,
                    None,
                    arguments,
                    self,
                );
                ne.pure = n.pure;
                oxc::Expression::NewExpression(ArenaBox::new_in(ne, self))
            }
            flow_ast::Expression::ObjectExpression(obj) => {
                let lowered = self.lower_object_expression(obj);
                oxc::Expression::ObjectExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Expression::ParenthesizedExpression(p) => {
                let inner = self.lower_expression(&p.expression);
                oxc::Expression::ParenthesizedExpression(oxc::ParenthesizedExpression::boxed(
                    convert::convert_span(p.span),
                    inner,
                    self,
                ))
            }
            flow_ast::Expression::SequenceExpression(seq) => {
                let mut expressions = ArenaVec::with_capacity_in(seq.expressions.len(), self);
                for e in &seq.expressions {
                    expressions.push(self.lower_expression(e));
                }
                oxc::Expression::SequenceExpression(oxc::SequenceExpression::boxed(
                    convert::convert_span(seq.span),
                    expressions,
                    self,
                ))
            }
            flow_ast::Expression::TaggedTemplateExpression(t) => {
                let tag = self.lower_expression(&t.tag);
                let quasi = self.lower_template_literal(&t.quasi);
                oxc::Expression::TaggedTemplateExpression(oxc::TaggedTemplateExpression::boxed(
                    convert::convert_span(t.span),
                    tag,
                    None,
                    quasi,
                    self,
                ))
            }
            flow_ast::Expression::ThisExpression(t) => oxc::Expression::ThisExpression(
                oxc::ThisExpression::boxed(convert::convert_span(t.span), self),
            ),
            flow_ast::Expression::UnaryExpression(u) => {
                let arg = self.lower_expression(&u.argument);
                oxc::Expression::UnaryExpression(oxc::UnaryExpression::boxed(
                    convert::convert_span(u.span),
                    convert::convert_unary_op(u.operator),
                    arg,
                    self,
                ))
            }
            flow_ast::Expression::UpdateExpression(u) => {
                let arg = self.lower_simple_assignment_target(&u.argument);
                oxc::Expression::UpdateExpression(oxc::UpdateExpression::boxed(
                    convert::convert_span(u.span),
                    convert::convert_update_op(u.operator),
                    u.prefix,
                    arg,
                    self,
                ))
            }
            flow_ast::Expression::YieldExpression(y) => {
                let arg = y.argument.as_ref().map(|e| self.lower_expression(e));
                oxc::Expression::YieldExpression(oxc::YieldExpression::boxed(
                    convert::convert_span(y.span),
                    y.delegate,
                    arg,
                    self,
                ))
            }
            flow_ast::Expression::PrivateInExpression(p) => {
                let right = self.lower_expression(&p.right);
                oxc::Expression::PrivateInExpression(oxc::PrivateInExpression::boxed(
                    convert::convert_span(p.span),
                    convert::convert_private_identifier(&p.left, self),
                    right,
                    self,
                ))
            }
            flow_ast::Expression::ComputedMemberExpression(m) => {
                let lowered = self.lower_computed_member(m);
                oxc::Expression::ComputedMemberExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Expression::StaticMemberExpression(m) => {
                let lowered = self.lower_static_member(m);
                oxc::Expression::StaticMemberExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Expression::PrivateFieldExpression(p) => {
                let lowered = self.lower_private_field(p);
                oxc::Expression::PrivateFieldExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Expression::JSXElement(el) => {
                let lowered = self.lower_jsx_element(el);
                oxc::Expression::JSXElement(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Expression::JSXFragment(frag) => {
                let lowered = self.lower_jsx_fragment(frag);
                oxc::Expression::JSXFragment(ArenaBox::new_in(lowered, self))
            }
            // Type-stripping expression wrappers: unwrap directly to runtime expression.
            flow_ast::Expression::TSAsExpression(e) => self.lower_expression(&e.expression),
            flow_ast::Expression::TSSatisfiesExpression(e) => self.lower_expression(&e.expression),
            flow_ast::Expression::TSTypeAssertion(e) => self.lower_expression(&e.expression),
            flow_ast::Expression::TSNonNullExpression(e) => self.lower_expression(&e.expression),
            flow_ast::Expression::TSInstantiationExpression(e) => {
                self.lower_expression(&e.expression)
            }
            flow_ast::Expression::FlowTypeCastExpression(e) => self.lower_expression(&e.expression),
            flow_ast::Expression::V8IntrinsicExpression(v) => {
                let arguments = self.lower_arguments(&v.arguments);
                oxc::Expression::V8IntrinsicExpression(oxc::V8IntrinsicExpression::boxed(
                    convert::convert_span(v.span),
                    convert::convert_identifier_name(&v.name, self),
                    arguments,
                    self,
                ))
            }
            // Lowered in subsequent diffs (B3 records, B4 match).
            flow_ast::Expression::FlowMatchExpression(m) => {
                let span = convert::convert_span(m.span);
                self.record_error(LoweringError::unsupported(span, "FlowMatchExpression"));
                convert::make_identifier_expr(span, "undefined", self)
            }
            flow_ast::Expression::FlowRecordExpression(r) => {
                let span = convert::convert_span(r.span);
                self.record_error(LoweringError::unsupported(span, "FlowRecordExpression"));
                convert::make_identifier_expr(span, "undefined", self)
            }
        }
    }

    fn lower_chain_element_to_expr(
        &mut self,
        el: &flow_ast::ChainElement<'_>,
    ) -> oxc::Expression<'b> {
        match el {
            flow_ast::ChainElement::CallExpression(call) => {
                let lowered = self.lower_call_expression(call);
                oxc::Expression::CallExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::ChainElement::TSNonNullExpression(nn) => {
                self.lower_expression(&nn.expression)
            }
            flow_ast::ChainElement::ComputedMemberExpression(m) => {
                let lowered = self.lower_computed_member(m);
                oxc::Expression::ComputedMemberExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::ChainElement::StaticMemberExpression(m) => {
                let lowered = self.lower_static_member(m);
                oxc::Expression::StaticMemberExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::ChainElement::PrivateFieldExpression(p) => {
                let lowered = self.lower_private_field(p);
                oxc::Expression::PrivateFieldExpression(ArenaBox::new_in(lowered, self))
            }
        }
    }

    pub fn lower_object_expression(
        &mut self,
        obj: &flow_ast::ObjectExpression<'_>,
    ) -> oxc::ObjectExpression<'b> {
        let mut properties = ArenaVec::with_capacity_in(obj.properties.len(), self);
        for item in &obj.properties {
            let lowered = match item {
                flow_ast::ObjectPropertyKind::ObjectProperty(p) => {
                    let key = self.lower_property_key(&p.key);
                    let value = self.lower_expression(&p.value);
                    oxc::ObjectPropertyKind::ObjectProperty(oxc::ObjectProperty::boxed(
                        convert::convert_span(p.span),
                        key,
                        value,
                        p.shorthand,
                        self,
                    ))
                }
                flow_ast::ObjectPropertyKind::MethodProperty(m) => {
                    let kind = match m.kind {
                        flow_ast::ObjectMethodKind::Method => oxc::ObjectMethodKind::Method,
                        flow_ast::ObjectMethodKind::Get => oxc::ObjectMethodKind::Get,
                        flow_ast::ObjectMethodKind::Set => oxc::ObjectMethodKind::Set,
                    };
                    let key = self.lower_property_key(&m.key);
                    let value = ArenaBox::new_in(self.lower_function(&m.value), self);
                    oxc::ObjectPropertyKind::MethodProperty(oxc::ObjectMethodProperty::boxed(
                        convert::convert_span(m.span),
                        kind,
                        key,
                        value,
                        self,
                    ))
                }
                flow_ast::ObjectPropertyKind::SpreadProperty(sp) => {
                    let lowered = self.lower_spread_element(sp);
                    oxc::ObjectPropertyKind::SpreadProperty(ArenaBox::new_in(lowered, self))
                }
            };
            properties.push(lowered);
        }
        oxc::ObjectExpression::new(convert::convert_span(obj.span), properties, self)
    }

    pub fn lower_property_key(&mut self, key: &flow_ast::PropertyKey<'_>) -> oxc::PropertyKey<'b> {
        match key {
            flow_ast::PropertyKey::StaticIdentifier(id) => oxc::PropertyKey::StaticIdentifier(
                ArenaBox::new_in(convert::convert_identifier_name(id, self), self),
            ),
            flow_ast::PropertyKey::StaticStringLiteral(s) => oxc::PropertyKey::StaticStringLiteral(
                ArenaBox::new_in(convert::convert_string_literal(s, self), self),
            ),
            flow_ast::PropertyKey::StaticNumericLiteral(n) => {
                oxc::PropertyKey::StaticNumericLiteral(ArenaBox::new_in(
                    convert::convert_numeric_literal(n, self),
                    self,
                ))
            }
            flow_ast::PropertyKey::StaticBigIntLiteral(b) => oxc::PropertyKey::StaticBigIntLiteral(
                ArenaBox::new_in(convert::convert_bigint_literal(b, self), self),
            ),
            flow_ast::PropertyKey::PrivateIdentifier(id) => oxc::PropertyKey::PrivateIdentifier(
                ArenaBox::new_in(convert::convert_private_identifier(id, self), self),
            ),
            other => match other.as_expression() {
                Some(e) => oxc::PropertyKey::from(self.lower_expression(e)),
                None => oxc::PropertyKey::StaticIdentifier(ArenaBox::new_in(
                    convert::make_identifier_name(convert::convert_span(other.span()), "_", self),
                    self,
                )),
            },
        }
    }

    pub fn lower_function(&mut self, f: &flow_ast::Function<'_>) -> oxc::Function<'b> {
        let span = convert::convert_span(f.span);
        let r#type = match f.r#type {
            flow_ast::FunctionType::FunctionDeclaration => oxc::FunctionType::FunctionDeclaration,
            flow_ast::FunctionType::FlowHookDeclaration => {
                self.metadata.hook_functions.insert(span);
                oxc::FunctionType::FunctionDeclaration
            }
            flow_ast::FunctionType::FunctionExpression => oxc::FunctionType::FunctionExpression,
            flow_ast::FunctionType::TSDeclareFunction => oxc::FunctionType::TSDeclareFunction,
            flow_ast::FunctionType::TSEmptyBodyFunctionExpression => {
                oxc::FunctionType::TSEmptyBodyFunctionExpression
            }
        };
        let id = f.id.as_ref().map(|id| {
            self.gen_id.add_usage(id.name.as_str());
            convert::convert_binding_identifier(id, self)
        });
        let params = ArenaBox::new_in(self.lower_formal_parameters(&f.params), self);
        let body = f
            .body
            .as_deref()
            .map(|b| ArenaBox::new_in(self.lower_function_body(b), self));
        let mut func = oxc::Function::new(
            span,
            r#type,
            id,
            f.generator,
            f.r#async,
            false,
            None,
            None,
            params,
            None,
            body,
            self,
        );
        func.pure = f.pure;
        func.pife = f.pife;
        func
    }

    pub fn lower_call_expression(
        &mut self,
        c: &flow_ast::CallExpression<'_>,
    ) -> oxc::CallExpression<'b> {
        let callee = self.lower_expression(&c.callee);
        let arguments = self.lower_arguments(&c.arguments);
        let mut call = oxc::CallExpression::new(
            convert::convert_span(c.span),
            callee,
            None,
            arguments,
            c.optional,
            self,
        );
        call.pure = c.pure;
        call
    }

    pub fn lower_arguments(
        &mut self,
        args: &[flow_ast::Argument<'_>],
    ) -> ArenaVec<'b, oxc::Argument<'b>> {
        let mut out = ArenaVec::with_capacity_in(args.len(), self);
        for arg in args {
            let lowered = match arg {
                flow_ast::Argument::SpreadElement(sp) => {
                    let s = self.lower_spread_element(sp);
                    oxc::Argument::SpreadElement(ArenaBox::new_in(s, self))
                }
                other => match other.as_expression() {
                    Some(e) => oxc::Argument::from(self.lower_expression(e)),
                    None => oxc::Argument::from(convert::make_identifier_expr(
                        convert::convert_span(other.span()),
                        "undefined",
                        self,
                    )),
                },
            };
            out.push(lowered);
        }
        out
    }

    pub fn lower_spread_element(
        &mut self,
        sp: &flow_ast::SpreadElement<'_>,
    ) -> oxc::SpreadElement<'b> {
        let arg = self.lower_expression(&sp.argument);
        oxc::SpreadElement::new(convert::convert_span(sp.span), arg, self)
    }

    pub fn lower_computed_member(
        &mut self,
        m: &flow_ast::ComputedMemberExpression<'_>,
    ) -> oxc::ComputedMemberExpression<'b> {
        let object = self.lower_expression(&m.object);
        let expression = self.lower_expression(&m.expression);
        oxc::ComputedMemberExpression::new(
            convert::convert_span(m.span),
            object,
            expression,
            m.optional,
            self,
        )
    }

    pub fn lower_static_member(
        &mut self,
        m: &flow_ast::StaticMemberExpression<'_>,
    ) -> oxc::StaticMemberExpression<'b> {
        let object = self.lower_expression(&m.object);
        oxc::StaticMemberExpression::new(
            convert::convert_span(m.span),
            object,
            convert::convert_identifier_name(&m.property, self),
            m.optional,
            self,
        )
    }

    pub fn lower_private_field(
        &mut self,
        p: &flow_ast::PrivateFieldExpression<'_>,
    ) -> oxc::PrivateFieldExpression<'b> {
        let object = self.lower_expression(&p.object);
        oxc::PrivateFieldExpression::new(
            convert::convert_span(p.span),
            object,
            convert::convert_private_identifier(&p.field, self),
            p.optional,
            self,
        )
    }

    pub fn lower_template_literal(
        &mut self,
        t: &flow_ast::TemplateLiteral<'_>,
    ) -> oxc::TemplateLiteral<'b> {
        let mut quasis = ArenaVec::with_capacity_in(t.quasis.len(), self);
        for q in &t.quasis {
            let value = oxc::TemplateElementValue {
                raw: convert::convert_str(q.value.raw, self),
                cooked: q.value.cooked.map(|c| convert::convert_js_str(c, self)),
            };
            quasis.push(oxc::TemplateElement::new(
                convert::convert_span(q.span),
                value,
                q.tail,
                self,
            ));
        }
        let mut expressions = ArenaVec::with_capacity_in(t.expressions.len(), self);
        for e in &t.expressions {
            expressions.push(self.lower_expression(e));
        }
        oxc::TemplateLiteral::new(convert::convert_span(t.span), quasis, expressions, self)
    }
}
