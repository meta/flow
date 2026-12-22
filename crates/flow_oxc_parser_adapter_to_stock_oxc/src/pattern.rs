/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Lowering of binding patterns, assignment targets, and formal parameters into stock `oxc_ast`,
//! stripping all Flow/TypeScript type annotations and optional modifiers.

use flow_oxc_ast::ast as flow_ast;
use flow_oxc_span::GetSpan;
use oxc_allocator::Box as ArenaBox;
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast as oxc;

use crate::Lowerer;
use crate::convert;

impl<'a, 'b> Lowerer<'a, 'b> {
    pub fn lower_binding_pattern(
        &mut self,
        pat: &flow_ast::BindingPattern<'_>,
    ) -> oxc::BindingPattern<'b> {
        match pat {
            flow_ast::BindingPattern::BindingIdentifier(id) => {
                self.gen_id.add_usage(id.name.as_str());
                oxc::BindingPattern::BindingIdentifier(ArenaBox::new_in(
                    convert::convert_binding_identifier(id, self),
                    self,
                ))
            }
            flow_ast::BindingPattern::ObjectPattern(obj) => {
                let mut properties = ArenaVec::with_capacity_in(obj.properties.len(), self);
                for p in &obj.properties {
                    let key = self.lower_property_key(&p.key);
                    let value = self.lower_binding_pattern(&p.value);
                    properties.push(oxc::BindingProperty::new(
                        convert::convert_span(p.span),
                        key,
                        value,
                        p.shorthand,
                        self,
                    ));
                }
                let rest = obj
                    .rest
                    .as_deref()
                    .map(|r| ArenaBox::new_in(self.lower_binding_rest_element(r), self));
                oxc::BindingPattern::ObjectPattern(oxc::ObjectPattern::boxed(
                    convert::convert_span(obj.span),
                    properties,
                    rest,
                    self,
                ))
            }
            flow_ast::BindingPattern::ArrayPattern(arr) => {
                let mut elements = ArenaVec::with_capacity_in(arr.elements.len(), self);
                for el in &arr.elements {
                    let lowered = match el {
                        flow_ast::ArrayPatternElement::Elision(e) => {
                            oxc::ArrayPatternElement::Elision(oxc::Elision::boxed(
                                convert::convert_span(e.span),
                                self,
                            ))
                        }
                        other => match other.as_binding_pattern() {
                            Some(p) => {
                                oxc::ArrayPatternElement::from(self.lower_binding_pattern(p))
                            }
                            None => oxc::ArrayPatternElement::Elision(oxc::Elision::boxed(
                                convert::convert_span(other.span()),
                                self,
                            )),
                        },
                    };
                    elements.push(lowered);
                }
                let rest = arr
                    .rest
                    .as_deref()
                    .map(|r| ArenaBox::new_in(self.lower_binding_rest_element(r), self));
                oxc::BindingPattern::ArrayPattern(oxc::ArrayPattern::boxed(
                    convert::convert_span(arr.span),
                    elements,
                    rest,
                    self,
                ))
            }
            flow_ast::BindingPattern::AssignmentPattern(ap) => {
                let left = self.lower_binding_pattern(&ap.left);
                let right = self.lower_expression(&ap.right);
                oxc::BindingPattern::AssignmentPattern(oxc::AssignmentPattern::boxed(
                    convert::convert_span(ap.span),
                    left,
                    right,
                    self,
                ))
            }
        }
    }

    pub fn lower_binding_rest_element(
        &mut self,
        rest: &flow_ast::BindingRestElement<'_>,
    ) -> oxc::BindingRestElement<'b> {
        let argument = self.lower_binding_pattern(&rest.argument);
        oxc::BindingRestElement::new(convert::convert_span(rest.span), argument, self)
    }

    pub fn lower_formal_parameters(
        &mut self,
        params: &flow_ast::FormalParameters<'_>,
    ) -> oxc::FormalParameters<'b> {
        let mut items = ArenaVec::with_capacity_in(params.items.len(), self);
        for p in &params.items {
            let pattern = self.lower_binding_pattern(&p.pattern);
            let initializer = p
                .initializer
                .as_ref()
                .map(|init| ArenaBox::new_in(self.lower_expression(init), self));
            items.push(oxc::FormalParameter::new(
                convert::convert_span(p.span),
                ArenaVec::new_in(self),
                pattern,
                None,
                initializer,
                false,
                None,
                false,
                false,
                self,
            ));
        }
        let rest = params.rest.as_deref().map(|r| {
            let rest_el = self.lower_binding_rest_element(&r.rest);
            oxc::FormalParameterRest::boxed(
                convert::convert_span(r.span),
                ArenaVec::new_in(self),
                rest_el,
                None,
                self,
            )
        });
        let kind = match params.kind {
            flow_ast::FormalParameterKind::FormalParameter => {
                oxc::FormalParameterKind::FormalParameter
            }
            flow_ast::FormalParameterKind::UniqueFormalParameters => {
                oxc::FormalParameterKind::UniqueFormalParameters
            }
            flow_ast::FormalParameterKind::ArrowFormalParameters => {
                oxc::FormalParameterKind::ArrowFormalParameters
            }
            flow_ast::FormalParameterKind::Signature => oxc::FormalParameterKind::Signature,
        };
        oxc::FormalParameters::new(convert::convert_span(params.span), kind, items, rest, self)
    }

    pub fn lower_assignment_target(
        &mut self,
        target: &flow_ast::AssignmentTarget<'_>,
    ) -> oxc::AssignmentTarget<'b> {
        match target {
            flow_ast::AssignmentTarget::AssignmentTargetIdentifier(id) => {
                self.gen_id.add_usage(id.name.as_str());
                oxc::AssignmentTarget::AssignmentTargetIdentifier(ArenaBox::new_in(
                    convert::convert_identifier_reference(id, self),
                    self,
                ))
            }
            flow_ast::AssignmentTarget::ComputedMemberExpression(m) => {
                let lowered = self.lower_computed_member(m);
                oxc::AssignmentTarget::ComputedMemberExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::AssignmentTarget::StaticMemberExpression(m) => {
                let lowered = self.lower_static_member(m);
                oxc::AssignmentTarget::StaticMemberExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::AssignmentTarget::PrivateFieldExpression(p) => {
                let lowered = self.lower_private_field(p);
                oxc::AssignmentTarget::PrivateFieldExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::AssignmentTarget::TSAsExpression(e) => {
                self.expr_to_assignment_target(&e.expression)
            }
            flow_ast::AssignmentTarget::TSSatisfiesExpression(e) => {
                self.expr_to_assignment_target(&e.expression)
            }
            flow_ast::AssignmentTarget::TSNonNullExpression(e) => {
                self.expr_to_assignment_target(&e.expression)
            }
            flow_ast::AssignmentTarget::TSTypeAssertion(e) => {
                self.expr_to_assignment_target(&e.expression)
            }
            flow_ast::AssignmentTarget::ArrayAssignmentTarget(arr) => {
                let mut elements = ArenaVec::with_capacity_in(arr.elements.len(), self);
                for el in &arr.elements {
                    let lowered = match el {
                        flow_ast::ArrayAssignmentTargetElement::Elision(e) => {
                            oxc::ArrayAssignmentTargetElement::Elision(oxc::Elision::boxed(
                                convert::convert_span(e.span),
                                self,
                            ))
                        }
                        other => match other.as_assignment_target_maybe_default() {
                            Some(t) => oxc::ArrayAssignmentTargetElement::from(
                                self.lower_assignment_target_maybe_default(t),
                            ),
                            None => oxc::ArrayAssignmentTargetElement::Elision(
                                oxc::Elision::boxed(convert::convert_span(other.span()), self),
                            ),
                        },
                    };
                    elements.push(lowered);
                }
                let rest = arr.rest.as_ref().map(|r| {
                    let t = self.lower_assignment_target(&r.target);
                    oxc::AssignmentTargetRest::boxed(convert::convert_span(r.span), t, self)
                });
                oxc::AssignmentTarget::ArrayAssignmentTarget(oxc::ArrayAssignmentTarget::boxed(
                    convert::convert_span(arr.span),
                    elements,
                    rest,
                    self,
                ))
            }
            flow_ast::AssignmentTarget::ObjectAssignmentTarget(obj) => {
                let mut properties = ArenaVec::with_capacity_in(obj.properties.len(), self);
                for p in &obj.properties {
                    let prop = match p {
                        flow_ast::AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(
                            id,
                        ) => {
                            self.gen_id.add_usage(id.binding.name.as_str());
                            let init = id.init.as_ref().map(|e| self.lower_expression(e));
                            oxc::AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(
                                oxc::AssignmentTargetPropertyIdentifier::boxed(
                                    convert::convert_span(id.span),
                                    convert::convert_identifier_reference(&id.binding, self),
                                    init,
                                    self,
                                ),
                            )
                        }
                        flow_ast::AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => {
                            let name = self.lower_property_key(&p.name);
                            let binding = self.lower_assignment_target_maybe_default(&p.binding);
                            oxc::AssignmentTargetProperty::AssignmentTargetPropertyProperty(
                                oxc::AssignmentTargetPropertyProperty::boxed(
                                    convert::convert_span(p.span),
                                    name,
                                    binding,
                                    self,
                                ),
                            )
                        }
                    };
                    properties.push(prop);
                }
                let rest = obj.rest.as_ref().map(|r| {
                    let t = self.lower_assignment_target(&r.target);
                    oxc::AssignmentTargetRest::boxed(convert::convert_span(r.span), t, self)
                });
                oxc::AssignmentTarget::ObjectAssignmentTarget(oxc::ObjectAssignmentTarget::boxed(
                    convert::convert_span(obj.span),
                    properties,
                    rest,
                    self,
                ))
            }
        }
    }

    pub fn lower_simple_assignment_target(
        &mut self,
        target: &flow_ast::SimpleAssignmentTarget<'_>,
    ) -> oxc::SimpleAssignmentTarget<'b> {
        match target {
            flow_ast::SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                self.gen_id.add_usage(id.name.as_str());
                oxc::SimpleAssignmentTarget::AssignmentTargetIdentifier(ArenaBox::new_in(
                    convert::convert_identifier_reference(id, self),
                    self,
                ))
            }
            flow_ast::SimpleAssignmentTarget::ComputedMemberExpression(m) => {
                let lowered = self.lower_computed_member(m);
                oxc::SimpleAssignmentTarget::ComputedMemberExpression(ArenaBox::new_in(
                    lowered, self,
                ))
            }
            flow_ast::SimpleAssignmentTarget::StaticMemberExpression(m) => {
                let lowered = self.lower_static_member(m);
                oxc::SimpleAssignmentTarget::StaticMemberExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::SimpleAssignmentTarget::PrivateFieldExpression(p) => {
                let lowered = self.lower_private_field(p);
                oxc::SimpleAssignmentTarget::PrivateFieldExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::SimpleAssignmentTarget::TSAsExpression(e) => {
                self.expr_to_simple_assignment_target(&e.expression)
            }
            flow_ast::SimpleAssignmentTarget::TSSatisfiesExpression(e) => {
                self.expr_to_simple_assignment_target(&e.expression)
            }
            flow_ast::SimpleAssignmentTarget::TSNonNullExpression(e) => {
                self.expr_to_simple_assignment_target(&e.expression)
            }
            flow_ast::SimpleAssignmentTarget::TSTypeAssertion(e) => {
                self.expr_to_simple_assignment_target(&e.expression)
            }
        }
    }

    fn lower_assignment_target_maybe_default(
        &mut self,
        target: &flow_ast::AssignmentTargetMaybeDefault<'_>,
    ) -> oxc::AssignmentTargetMaybeDefault<'b> {
        match target {
            flow_ast::AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(d) => {
                let binding = self.lower_assignment_target(&d.binding);
                let init = self.lower_expression(&d.init);
                oxc::AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(
                    oxc::AssignmentTargetWithDefault::boxed(
                        convert::convert_span(d.span),
                        binding,
                        init,
                        self,
                    ),
                )
            }
            other => match other.as_assignment_target() {
                Some(t) => oxc::AssignmentTargetMaybeDefault::from(self.lower_assignment_target(t)),
                None => {
                    oxc::AssignmentTargetMaybeDefault::AssignmentTargetIdentifier(ArenaBox::new_in(
                        convert::make_identifier_reference(
                            convert::convert_span(other.span()),
                            "undefined",
                            self,
                        ),
                        self,
                    ))
                }
            },
        }
    }

    fn expr_to_assignment_target(
        &mut self,
        expr: &flow_ast::Expression<'_>,
    ) -> oxc::AssignmentTarget<'b> {
        match expr {
            flow_ast::Expression::ParenthesizedExpression(p) => {
                self.expr_to_assignment_target(&p.expression)
            }
            flow_ast::Expression::TSAsExpression(e) => {
                self.expr_to_assignment_target(&e.expression)
            }
            flow_ast::Expression::TSSatisfiesExpression(e) => {
                self.expr_to_assignment_target(&e.expression)
            }
            flow_ast::Expression::TSNonNullExpression(e) => {
                self.expr_to_assignment_target(&e.expression)
            }
            flow_ast::Expression::TSTypeAssertion(e) => {
                self.expr_to_assignment_target(&e.expression)
            }
            flow_ast::Expression::FlowTypeCastExpression(e) => {
                self.expr_to_assignment_target(&e.expression)
            }
            flow_ast::Expression::Identifier(id) => {
                self.gen_id.add_usage(id.name.as_str());
                oxc::AssignmentTarget::AssignmentTargetIdentifier(ArenaBox::new_in(
                    convert::convert_identifier_reference(id, self),
                    self,
                ))
            }
            flow_ast::Expression::ComputedMemberExpression(m) => {
                let lowered = self.lower_computed_member(m);
                oxc::AssignmentTarget::ComputedMemberExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Expression::StaticMemberExpression(m) => {
                let lowered = self.lower_static_member(m);
                oxc::AssignmentTarget::StaticMemberExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Expression::PrivateFieldExpression(p) => {
                let lowered = self.lower_private_field(p);
                oxc::AssignmentTarget::PrivateFieldExpression(ArenaBox::new_in(lowered, self))
            }
            other => oxc::AssignmentTarget::AssignmentTargetIdentifier(ArenaBox::new_in(
                convert::make_identifier_reference(
                    convert::convert_span(other.span()),
                    "undefined",
                    self,
                ),
                self,
            )),
        }
    }

    fn expr_to_simple_assignment_target(
        &mut self,
        expr: &flow_ast::Expression<'_>,
    ) -> oxc::SimpleAssignmentTarget<'b> {
        match expr {
            flow_ast::Expression::ParenthesizedExpression(p) => {
                self.expr_to_simple_assignment_target(&p.expression)
            }
            flow_ast::Expression::TSAsExpression(e) => {
                self.expr_to_simple_assignment_target(&e.expression)
            }
            flow_ast::Expression::TSSatisfiesExpression(e) => {
                self.expr_to_simple_assignment_target(&e.expression)
            }
            flow_ast::Expression::TSNonNullExpression(e) => {
                self.expr_to_simple_assignment_target(&e.expression)
            }
            flow_ast::Expression::TSTypeAssertion(e) => {
                self.expr_to_simple_assignment_target(&e.expression)
            }
            flow_ast::Expression::FlowTypeCastExpression(e) => {
                self.expr_to_simple_assignment_target(&e.expression)
            }
            flow_ast::Expression::Identifier(id) => {
                self.gen_id.add_usage(id.name.as_str());
                oxc::SimpleAssignmentTarget::AssignmentTargetIdentifier(ArenaBox::new_in(
                    convert::convert_identifier_reference(id, self),
                    self,
                ))
            }
            flow_ast::Expression::ComputedMemberExpression(m) => {
                let lowered = self.lower_computed_member(m);
                oxc::SimpleAssignmentTarget::ComputedMemberExpression(ArenaBox::new_in(
                    lowered, self,
                ))
            }
            flow_ast::Expression::StaticMemberExpression(m) => {
                let lowered = self.lower_static_member(m);
                oxc::SimpleAssignmentTarget::StaticMemberExpression(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Expression::PrivateFieldExpression(p) => {
                let lowered = self.lower_private_field(p);
                oxc::SimpleAssignmentTarget::PrivateFieldExpression(ArenaBox::new_in(lowered, self))
            }
            other => oxc::SimpleAssignmentTarget::AssignmentTargetIdentifier(ArenaBox::new_in(
                convert::make_identifier_reference(
                    convert::convert_span(other.span()),
                    "undefined",
                    self,
                ),
                self,
            )),
        }
    }
}
