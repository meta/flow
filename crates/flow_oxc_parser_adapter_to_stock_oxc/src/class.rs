/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Lowering of class declarations and expressions into stock `oxc_ast`,
//! stripping TypeScript/Flow type annotations, implements, abstract/declare
//! members, and index signatures.

use flow_oxc_ast::ast as flow_ast;
use oxc_allocator::Box as ArenaBox;
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast as oxc;

use crate::Lowerer;
use crate::convert;

impl<'a, 'b> Lowerer<'a, 'b> {
    pub fn lower_class(&mut self, c: &flow_ast::Class<'_>) -> oxc::Class<'b> {
        let r#type = match c.r#type {
            flow_ast::ClassType::ClassDeclaration | flow_ast::ClassType::FlowRecordDeclaration => {
                oxc::ClassType::ClassDeclaration
            }
            flow_ast::ClassType::ClassExpression => oxc::ClassType::ClassExpression,
        };
        let mut decorators = ArenaVec::with_capacity_in(c.decorators.len(), self);
        for d in &c.decorators {
            decorators.push(self.lower_decorator(d));
        }
        let id = c.id.as_ref().map(|id| {
            self.gen_id.add_usage(id.name.as_str());
            convert::convert_binding_identifier(id, self)
        });
        let heritage = c.heritage.as_ref().map(|h| {
            let expr = self.lower_expression(&h.expression);
            oxc::ClassHeritage::new(expr, None, self)
        });

        let mut body_items = ArenaVec::with_capacity_in(c.body.body.len(), self);
        for el in &c.body.body {
            if let Some(lowered) = self.lower_class_element(el) {
                body_items.push(lowered);
            }
        }
        let body = oxc::ClassBody::boxed(convert::convert_span(c.body.span), body_items, self);

        oxc::Class::new(
            convert::convert_span(c.span),
            r#type,
            decorators,
            id,
            None,
            heritage,
            ArenaVec::new_in(self),
            body,
            false,
            false,
            self,
        )
    }

    pub fn lower_decorator(&mut self, d: &flow_ast::Decorator<'_>) -> oxc::Decorator<'b> {
        let expr = self.lower_expression(&d.expression);
        oxc::Decorator::new(convert::convert_span(d.span), expr, self)
    }

    pub(crate) fn lower_class_element_public(
        &mut self,
        el: &flow_ast::ClassElement<'_>,
    ) -> Option<oxc::ClassElement<'b>> {
        self.lower_class_element(el)
    }

    fn lower_class_element(
        &mut self,
        el: &flow_ast::ClassElement<'_>,
    ) -> Option<oxc::ClassElement<'b>> {
        match el {
            flow_ast::ClassElement::StaticBlock(sb) => {
                let body = self.lower_statement_list(&sb.body);
                Some(oxc::ClassElement::StaticBlock(oxc::StaticBlock::boxed(
                    convert::convert_span(sb.span),
                    body,
                    self,
                )))
            }
            flow_ast::ClassElement::MethodDefinition(m) => {
                if m.r#type == flow_ast::MethodDefinitionType::TSAbstractMethodDefinition
                    || m.value.body.is_none()
                {
                    return None;
                }
                let mut decorators = ArenaVec::with_capacity_in(m.decorators.len(), self);
                for d in &m.decorators {
                    decorators.push(self.lower_decorator(d));
                }
                let kind = match m.kind {
                    flow_ast::MethodDefinitionKind::Constructor => {
                        oxc::MethodDefinitionKind::Constructor
                    }
                    flow_ast::MethodDefinitionKind::Method => oxc::MethodDefinitionKind::Method,
                    flow_ast::MethodDefinitionKind::Get => oxc::MethodDefinitionKind::Get,
                    flow_ast::MethodDefinitionKind::Set => oxc::MethodDefinitionKind::Set,
                };
                let key = self.lower_property_key(&m.key);
                let value = ArenaBox::new_in(self.lower_function(&m.value), self);
                Some(oxc::ClassElement::MethodDefinition(
                    oxc::MethodDefinition::boxed(
                        convert::convert_span(m.span),
                        oxc::MethodDefinitionType::MethodDefinition,
                        decorators,
                        key,
                        value,
                        kind,
                        m.r#static,
                        false,
                        false,
                        None,
                        self,
                    ),
                ))
            }
            flow_ast::ClassElement::PropertyDefinition(p) => {
                if p.declare
                    || p.r#type == flow_ast::PropertyDefinitionType::TSAbstractPropertyDefinition
                {
                    return None;
                }
                let mut decorators = ArenaVec::with_capacity_in(p.decorators.len(), self);
                for d in &p.decorators {
                    decorators.push(self.lower_decorator(d));
                }
                let key = self.lower_property_key(&p.key);
                let value = p.value.as_ref().map(|e| self.lower_expression(e));
                Some(oxc::ClassElement::PropertyDefinition(
                    oxc::PropertyDefinition::boxed(
                        convert::convert_span(p.span),
                        oxc::PropertyDefinitionType::PropertyDefinition,
                        decorators,
                        key,
                        None,
                        value,
                        p.r#static,
                        false,
                        false,
                        false,
                        false,
                        false,
                        None,
                        self,
                    ),
                ))
            }
            flow_ast::ClassElement::AccessorProperty(a) => {
                if a.r#type == flow_ast::AccessorPropertyType::TSAbstractAccessorProperty {
                    return None;
                }
                let mut decorators = ArenaVec::with_capacity_in(a.decorators.len(), self);
                for d in &a.decorators {
                    decorators.push(self.lower_decorator(d));
                }
                let key = self.lower_property_key(&a.key);
                let value = a.value.as_ref().map(|e| self.lower_expression(e));
                Some(oxc::ClassElement::AccessorProperty(
                    oxc::AccessorProperty::boxed(
                        convert::convert_span(a.span),
                        oxc::AccessorPropertyType::AccessorProperty,
                        decorators,
                        key,
                        None,
                        value,
                        a.r#static,
                        false,
                        false,
                        None,
                        self,
                    ),
                ))
            }
            flow_ast::ClassElement::TSIndexSignature(_)
            | flow_ast::ClassElement::FlowObjectTypeIndexer(_)
            | flow_ast::ClassElement::FlowObjectTypeCallProperty(_) => None,
        }
    }
}
