/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Lowering of JSX AST nodes into stock `oxc_ast` (stripping JSX type arguments).

use flow_oxc_ast::ast as flow_ast;
use oxc_allocator::Box as ArenaBox;
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast as oxc;

use crate::Lowerer;
use crate::convert;

impl<'a, 'b> Lowerer<'a, 'b> {
    pub fn lower_jsx_element(&mut self, el: &flow_ast::JSXElement<'_>) -> oxc::JSXElement<'b> {
        let name = self.lower_jsx_element_name(&el.opening_element.name);
        let attributes = self.lower_jsx_attributes(&el.opening_element.attributes);
        let opening_element = oxc::JSXOpeningElement::boxed(
            convert::convert_span(el.opening_element.span),
            name,
            None,
            attributes,
            self,
        );
        let children = self.lower_jsx_children(&el.children);
        let closing_element = el.closing_element.as_deref().map(|c| {
            let close_name = self.lower_jsx_element_name(&c.name);
            oxc::JSXClosingElement::boxed(convert::convert_span(c.span), close_name, self)
        });
        oxc::JSXElement::new(
            convert::convert_span(el.span),
            opening_element,
            children,
            closing_element,
            self,
        )
    }

    pub fn lower_jsx_fragment(&mut self, frag: &flow_ast::JSXFragment<'_>) -> oxc::JSXFragment<'b> {
        let opening_fragment =
            oxc::JSXOpeningFragment::new(convert::convert_span(frag.opening_fragment.span), self);
        let children = self.lower_jsx_children(&frag.children);
        let closing_fragment =
            oxc::JSXClosingFragment::new(convert::convert_span(frag.closing_fragment.span), self);
        oxc::JSXFragment::new(
            convert::convert_span(frag.span),
            opening_fragment,
            children,
            closing_fragment,
            self,
        )
    }

    fn lower_jsx_element_name(
        &mut self,
        name: &flow_ast::JSXElementName<'_>,
    ) -> oxc::JSXElementName<'b> {
        match name {
            flow_ast::JSXElementName::Identifier(id) => oxc::JSXElementName::Identifier(
                ArenaBox::new_in(self.lower_jsx_identifier(id), self),
            ),
            flow_ast::JSXElementName::IdentifierReference(id) => {
                self.gen_id.add_usage(id.name.as_str());
                oxc::JSXElementName::IdentifierReference(ArenaBox::new_in(
                    convert::convert_identifier_reference(id, self),
                    self,
                ))
            }
            flow_ast::JSXElementName::NamespacedName(ns) => oxc::JSXElementName::NamespacedName(
                ArenaBox::new_in(self.lower_jsx_namespaced_name(ns), self),
            ),
            flow_ast::JSXElementName::MemberExpression(m) => {
                let lowered = self.lower_jsx_member_expression(m);
                oxc::JSXElementName::MemberExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::JSXElementName::ThisExpression(t) => oxc::JSXElementName::ThisExpression(
                oxc::ThisExpression::boxed(convert::convert_span(t.span), self),
            ),
        }
    }

    fn lower_jsx_identifier(&self, id: &flow_ast::JSXIdentifier<'_>) -> oxc::JSXIdentifier<'b> {
        oxc::JSXIdentifier::new(
            convert::convert_span(id.span),
            convert::convert_str(id.name, self),
            self,
        )
    }

    fn lower_jsx_namespaced_name(
        &self,
        ns: &flow_ast::JSXNamespacedName<'_>,
    ) -> oxc::JSXNamespacedName<'b> {
        oxc::JSXNamespacedName::new(
            convert::convert_span(ns.span),
            self.lower_jsx_identifier(&ns.namespace),
            self.lower_jsx_identifier(&ns.name),
            self,
        )
    }

    fn lower_jsx_member_expression(
        &mut self,
        m: &flow_ast::JSXMemberExpression<'_>,
    ) -> oxc::JSXMemberExpression<'b> {
        let object = match &m.object {
            flow_ast::JSXMemberExpressionObject::IdentifierReference(id) => {
                self.gen_id.add_usage(id.name.as_str());
                oxc::JSXMemberExpressionObject::IdentifierReference(ArenaBox::new_in(
                    convert::convert_identifier_reference(id, self),
                    self,
                ))
            }
            flow_ast::JSXMemberExpressionObject::MemberExpression(inner) => {
                let lowered = self.lower_jsx_member_expression(inner);
                oxc::JSXMemberExpressionObject::MemberExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::JSXMemberExpressionObject::ThisExpression(t) => {
                oxc::JSXMemberExpressionObject::ThisExpression(oxc::ThisExpression::boxed(
                    convert::convert_span(t.span),
                    self,
                ))
            }
        };
        let property = self.lower_jsx_identifier(&m.property);
        oxc::JSXMemberExpression::new(convert::convert_span(m.span), object, property, self)
    }

    fn lower_jsx_attributes(
        &mut self,
        attrs: &[flow_ast::JSXAttributeItem<'_>],
    ) -> ArenaVec<'b, oxc::JSXAttributeItem<'b>> {
        let mut out = ArenaVec::with_capacity_in(attrs.len(), self);
        for item in attrs {
            let lowered = match item {
                flow_ast::JSXAttributeItem::Attribute(attr) => {
                    let name = match &attr.name {
                        flow_ast::JSXAttributeName::Identifier(id) => {
                            oxc::JSXAttributeName::Identifier(ArenaBox::new_in(
                                self.lower_jsx_identifier(id),
                                self,
                            ))
                        }
                        flow_ast::JSXAttributeName::NamespacedName(ns) => {
                            oxc::JSXAttributeName::NamespacedName(ArenaBox::new_in(
                                self.lower_jsx_namespaced_name(ns),
                                self,
                            ))
                        }
                    };
                    let value = attr.value.as_ref().map(|v| match v {
                        flow_ast::JSXAttributeValue::StringLiteral(s) => {
                            oxc::JSXAttributeValue::StringLiteral(ArenaBox::new_in(
                                convert::convert_string_literal(s, self),
                                self,
                            ))
                        }
                        flow_ast::JSXAttributeValue::ExpressionContainer(ec) => {
                            let c = self.lower_jsx_expression_container(ec);
                            oxc::JSXAttributeValue::ExpressionContainer(ArenaBox::new_in(c, self))
                        }
                        flow_ast::JSXAttributeValue::Element(e) => {
                            let el = self.lower_jsx_element(e);
                            oxc::JSXAttributeValue::Element(ArenaBox::new_in(el, self))
                        }
                        flow_ast::JSXAttributeValue::Fragment(f) => {
                            let fr = self.lower_jsx_fragment(f);
                            oxc::JSXAttributeValue::Fragment(ArenaBox::new_in(fr, self))
                        }
                    });
                    oxc::JSXAttributeItem::Attribute(oxc::JSXAttribute::boxed(
                        convert::convert_span(attr.span),
                        name,
                        value,
                        self,
                    ))
                }
                flow_ast::JSXAttributeItem::SpreadAttribute(sp) => {
                    let arg = self.lower_expression(&sp.argument);
                    oxc::JSXAttributeItem::SpreadAttribute(oxc::JSXSpreadAttribute::boxed(
                        convert::convert_span(sp.span),
                        arg,
                        self,
                    ))
                }
            };
            out.push(lowered);
        }
        out
    }

    fn lower_jsx_expression_container(
        &mut self,
        ec: &flow_ast::JSXExpressionContainer<'_>,
    ) -> oxc::JSXExpressionContainer<'b> {
        let expression = match &ec.expression {
            flow_ast::JSXExpression::EmptyExpression(e) => oxc::JSXExpression::EmptyExpression(
                oxc::JSXEmptyExpression::boxed(convert::convert_span(e.span), self),
            ),
            other => match other.as_expression() {
                Some(e) => oxc::JSXExpression::from(self.lower_expression(e)),
                None => oxc::JSXExpression::EmptyExpression(oxc::JSXEmptyExpression::boxed(
                    convert::convert_span(ec.span),
                    self,
                )),
            },
        };
        oxc::JSXExpressionContainer::new(convert::convert_span(ec.span), expression, self)
    }

    fn lower_jsx_children(
        &mut self,
        children: &[flow_ast::JSXChild<'_>],
    ) -> ArenaVec<'b, oxc::JSXChild<'b>> {
        let mut out = ArenaVec::with_capacity_in(children.len(), self);
        for child in children {
            let lowered = match child {
                flow_ast::JSXChild::Text(t) => oxc::JSXChild::Text(oxc::JSXText::boxed(
                    convert::convert_span(t.span),
                    convert::convert_str(t.value, self),
                    t.raw.map(|r| convert::convert_str(r, self)),
                    self,
                )),
                flow_ast::JSXChild::ExpressionContainer(ec) => {
                    let c = self.lower_jsx_expression_container(ec);
                    oxc::JSXChild::ExpressionContainer(ArenaBox::new_in(c, self))
                }
                flow_ast::JSXChild::Element(e) => {
                    let el = self.lower_jsx_element(e);
                    oxc::JSXChild::Element(ArenaBox::new_in(el, self))
                }
                flow_ast::JSXChild::Fragment(f) => {
                    let fr = self.lower_jsx_fragment(f);
                    oxc::JSXChild::Fragment(ArenaBox::new_in(fr, self))
                }
                flow_ast::JSXChild::Spread(sp) => {
                    let expr = self.lower_expression(&sp.expression);
                    oxc::JSXChild::Spread(oxc::JSXSpreadChild::boxed(
                        convert::convert_span(sp.span),
                        expr,
                        self,
                    ))
                }
            };
            out.push(lowered);
        }
        out
    }
}
