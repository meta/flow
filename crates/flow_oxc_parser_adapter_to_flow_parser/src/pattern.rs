/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Conversion of binding patterns, assignment targets, and function parameters
//! from `flow_oxc_ast` into `flow_parser::ast::{pattern, function}`.

use std::sync::Arc;

use dupe::Dupe;
use flow_oxc_ast::ast as oxc;
use flow_oxc_span::GetSpan;
use flow_parser::ast;
use flow_parser::ast::pattern;
use flow_parser::ast::types;
use flow_parser::loc::Loc;

use crate::Converter;
use crate::literal;

impl<'a> Converter<'a> {
    pub fn convert_binding_pattern(
        &self,
        pat: &oxc::BindingPattern<'_>,
        annot: Option<&oxc::TSTypeAnnotation<'_>>,
        optional: bool,
    ) -> pattern::Pattern<Loc, Loc> {
        let end = annot
            .map_or(pat.span().end, |a| a.span.end)
            .max(pat.span().start);
        let loc = self
            .spans
            .loc(flow_oxc_span::Span::new(pat.span().start, end));
        let annot_or_hint = self.convert_type_annotation_or_hint(annot, pat.span().end);
        match pat {
            oxc::BindingPattern::BindingIdentifier(id) => pattern::Pattern::Identifier {
                loc,
                inner: Arc::new(pattern::Identifier {
                    name: self.convert_binding_identifier_with_comments(id),
                    annot: annot_or_hint,
                    optional,
                }),
            },
            oxc::BindingPattern::ObjectPattern(obj) => {
                let mut properties =
                    Vec::with_capacity(obj.properties.len() + usize::from(obj.rest.is_some()));
                for prop in &obj.properties {
                    let (inner_pat, default) = match &prop.value {
                        oxc::BindingPattern::AssignmentPattern(assign) => (
                            self.convert_binding_pattern(&assign.left, None, false),
                            Some(self.convert_expression(&assign.right)),
                        ),
                        other => (self.convert_binding_pattern(other, None, false), None),
                    };
                    properties.push(pattern::object::Property::NormalProperty(
                        pattern::object::NormalProperty {
                            loc: self.spans.loc(prop.span),
                            key: self.convert_pattern_object_key(&prop.key),
                            pattern: inner_pat,
                            default,
                            shorthand: prop.shorthand,
                        },
                    ));
                }
                if let Some(rest) = &obj.rest {
                    properties.push(pattern::object::Property::RestElement(
                        pattern::RestElement {
                            loc: self.spans.loc(rest.span),
                            argument: self.convert_binding_pattern(&rest.argument, None, false),
                            comments: self.leading_comments_for(rest.span.start),
                        },
                    ));
                }
                pattern::Pattern::Object {
                    loc,
                    inner: Arc::new(pattern::Object {
                        properties: Arc::from(properties),
                        annot: annot_or_hint,
                        optional,
                        comments: self.leading_comments_with_internal_for(obj.span.start),
                    }),
                }
            }
            oxc::BindingPattern::ArrayPattern(arr) => {
                let mut elements =
                    Vec::with_capacity(arr.elements.len() + usize::from(arr.rest.is_some()));
                for el in &arr.elements {
                    match el {
                        oxc::ArrayPatternElement::Elision(hole) => {
                            elements.push(pattern::array::Element::Hole(self.spans.loc(hole.span)));
                        }
                        oxc::ArrayPatternElement::AssignmentPattern(assign) => {
                            elements.push(pattern::array::Element::NormalElement(
                                pattern::array::NormalElement {
                                    loc: self.spans.loc(assign.span),
                                    argument: self.convert_binding_pattern(
                                        &assign.left,
                                        None,
                                        false,
                                    ),
                                    default: Some(self.convert_expression(&assign.right)),
                                },
                            ));
                        }
                        other => {
                            let el_loc = self.spans.loc(other.span());
                            let argument = match other.as_binding_pattern() {
                                Some(bp) => self.convert_binding_pattern(bp, None, false),
                                None => pattern::Pattern::Expression {
                                    loc: el_loc.dupe(),
                                    inner: Arc::new(literal::make_null_literal_expr(el_loc.dupe())),
                                },
                            };
                            elements.push(pattern::array::Element::NormalElement(
                                pattern::array::NormalElement {
                                    loc: el_loc,
                                    argument,
                                    default: None,
                                },
                            ));
                        }
                    }
                }
                if let Some(rest) = &arr.rest {
                    elements.push(pattern::array::Element::RestElement(pattern::RestElement {
                        loc: self.spans.loc(rest.span),
                        argument: self.convert_binding_pattern(&rest.argument, None, false),
                        comments: self.leading_comments_for(rest.span.start),
                    }));
                }
                pattern::Pattern::Array {
                    loc,
                    inner: Arc::new(pattern::Array {
                        elements: Arc::from(elements),
                        annot: annot_or_hint,
                        optional,
                        comments: self.leading_comments_with_internal_for(arr.span.start),
                    }),
                }
            }
            oxc::BindingPattern::AssignmentPattern(assign) => {
                // Bare AssignmentPattern outside a property/element/param falls back to its LHS.
                self.convert_binding_pattern(&assign.left, annot, optional)
            }
        }
    }

    pub fn convert_pattern_object_key(
        &self,
        key: &oxc::PropertyKey<'_>,
    ) -> pattern::object::Key<Loc, Loc> {
        match key {
            oxc::PropertyKey::StaticIdentifier(id) => {
                pattern::object::Key::Identifier(literal::convert_identifier_name(&self.spans, id))
            }
            oxc::PropertyKey::StaticStringLiteral(s) => pattern::object::Key::StringLiteral((
                self.spans.loc(s.span),
                literal::convert_string_literal(&self.spans, s),
            )),
            oxc::PropertyKey::StaticNumericLiteral(n) => pattern::object::Key::NumberLiteral((
                self.spans.loc(n.span),
                literal::convert_numeric_literal(&self.spans, n),
            )),
            oxc::PropertyKey::StaticBigIntLiteral(b) => pattern::object::Key::BigIntLiteral((
                self.spans.loc(b.span),
                literal::convert_bigint_literal(&self.spans, b),
            )),
            other => {
                let expr = match other.as_expression() {
                    Some(e) => self.convert_expression(e),
                    None => literal::make_null_literal_expr(self.spans.loc(other.span())),
                };
                pattern::object::Key::Computed(ast::ComputedKey {
                    loc: self.spans.loc(other.span()),
                    expression: expr,
                    comments: None,
                })
            }
        }
    }

    pub fn convert_assignment_target(
        &self,
        target: &oxc::AssignmentTarget<'_>,
    ) -> pattern::Pattern<Loc, Loc> {
        if let Some(simple) = target.as_simple_assignment_target() {
            return self.convert_simple_assignment_target_as_pattern(simple);
        }
        match target {
            oxc::AssignmentTarget::ArrayAssignmentTarget(arr) => {
                self.convert_array_assignment_target(arr)
            }
            oxc::AssignmentTarget::ObjectAssignmentTarget(obj) => {
                self.convert_object_assignment_target(obj)
            }
            other => {
                let loc = self.spans.loc(other.span());
                pattern::Pattern::Expression {
                    loc: loc.dupe(),
                    inner: Arc::new(literal::make_null_literal_expr(loc)),
                }
            }
        }
    }

    pub fn convert_simple_assignment_target_as_pattern(
        &self,
        target: &oxc::SimpleAssignmentTarget<'_>,
    ) -> pattern::Pattern<Loc, Loc> {
        let loc = self.spans.loc(target.span());
        match target {
            oxc::SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                pattern::Pattern::Identifier {
                    loc,
                    inner: Arc::new(pattern::Identifier {
                        name: self.convert_identifier_reference_with_comments(id),
                        annot: types::AnnotationOrHint::Missing(self.spans.point_loc(id.span.end)),
                        optional: false,
                    }),
                }
            }
            other => pattern::Pattern::Expression {
                loc,
                inner: Arc::new(self.convert_simple_assignment_target_as_expr(other)),
            },
        }
    }

    pub fn convert_simple_assignment_target_as_expr(
        &self,
        target: &oxc::SimpleAssignmentTarget<'_>,
    ) -> ast::expression::Expression<Loc, Loc> {
        let loc = self.spans.loc(target.span());
        match target {
            oxc::SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                ast::expression::Expression::new(ast::expression::ExpressionInner::Identifier {
                    loc,
                    inner: self.convert_identifier_reference_with_comments(id),
                })
            }
            oxc::SimpleAssignmentTarget::TSAsExpression(as_expr) => {
                self.convert_ts_as_expression(as_expr)
            }
            oxc::SimpleAssignmentTarget::TSSatisfiesExpression(sat) => {
                self.convert_ts_satisfies_expression(sat)
            }
            oxc::SimpleAssignmentTarget::TSNonNullExpression(nn) => {
                self.convert_ts_non_null_expression(nn)
            }
            oxc::SimpleAssignmentTarget::TSTypeAssertion(ta) => self.convert_ts_type_assertion(ta),
            oxc::SimpleAssignmentTarget::ComputedMemberExpression(m) => {
                self.convert_computed_member(m)
            }
            oxc::SimpleAssignmentTarget::StaticMemberExpression(m) => self.convert_static_member(m),
            oxc::SimpleAssignmentTarget::PrivateFieldExpression(m) => self.convert_private_field(m),
        }
    }

    fn convert_array_assignment_target(
        &self,
        arr: &oxc::ArrayAssignmentTarget<'_>,
    ) -> pattern::Pattern<Loc, Loc> {
        let loc = self.spans.loc(arr.span);
        let mut elements = Vec::with_capacity(arr.elements.len() + usize::from(arr.rest.is_some()));
        for el in &arr.elements {
            match el {
                oxc::ArrayAssignmentTargetElement::Elision(hole) => {
                    elements.push(pattern::array::Element::Hole(self.spans.loc(hole.span)));
                }
                oxc::ArrayAssignmentTargetElement::AssignmentTargetWithDefault(def) => {
                    elements.push(pattern::array::Element::NormalElement(
                        pattern::array::NormalElement {
                            loc: self.spans.loc(def.span),
                            argument: self.convert_assignment_target(&def.binding),
                            default: Some(self.convert_expression(&def.init)),
                        },
                    ));
                }
                other => {
                    let el_loc = self.spans.loc(other.span());
                    let argument = match other.as_assignment_target() {
                        Some(t) => self.convert_assignment_target(t),
                        None => pattern::Pattern::Expression {
                            loc: el_loc.dupe(),
                            inner: Arc::new(literal::make_null_literal_expr(el_loc.dupe())),
                        },
                    };
                    elements.push(pattern::array::Element::NormalElement(
                        pattern::array::NormalElement {
                            loc: el_loc,
                            argument,
                            default: None,
                        },
                    ));
                }
            }
        }
        if let Some(rest) = &arr.rest {
            elements.push(pattern::array::Element::RestElement(pattern::RestElement {
                loc: self.spans.loc(rest.span),
                argument: self.convert_assignment_target(&rest.target),
                comments: None,
            }));
        }
        pattern::Pattern::Array {
            loc,
            inner: Arc::new(pattern::Array {
                elements: Arc::from(elements),
                annot: types::AnnotationOrHint::Missing(self.spans.point_loc(arr.span.end)),
                optional: false,
                comments: None,
            }),
        }
    }

    fn convert_object_assignment_target(
        &self,
        obj: &oxc::ObjectAssignmentTarget<'_>,
    ) -> pattern::Pattern<Loc, Loc> {
        let loc = self.spans.loc(obj.span);
        let mut properties =
            Vec::with_capacity(obj.properties.len() + usize::from(obj.rest.is_some()));
        for prop in &obj.properties {
            match prop {
                oxc::AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(id_prop) => {
                    let ident =
                        literal::convert_identifier_reference(&self.spans, &id_prop.binding);
                    let id_loc = ident.loc.dupe();
                    properties.push(pattern::object::Property::NormalProperty(
                        pattern::object::NormalProperty {
                            loc: self.spans.loc(id_prop.span),
                            key: pattern::object::Key::Identifier(ident.dupe()),
                            pattern: pattern::Pattern::Identifier {
                                loc: id_loc,
                                inner: Arc::new(pattern::Identifier {
                                    name: ident,
                                    annot: types::AnnotationOrHint::Missing(
                                        self.spans.point_loc(id_prop.binding.span.end),
                                    ),
                                    optional: false,
                                }),
                            },
                            default: id_prop.init.as_ref().map(|e| self.convert_expression(e)),
                            shorthand: true,
                        },
                    ));
                }
                oxc::AssignmentTargetProperty::AssignmentTargetPropertyProperty(prop_prop) => {
                    let (inner_pat, default) = match &prop_prop.binding {
                        oxc::AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(def) => (
                            self.convert_assignment_target(&def.binding),
                            Some(self.convert_expression(&def.init)),
                        ),
                        other => match other.as_assignment_target() {
                            Some(t) => (self.convert_assignment_target(t), None),
                            None => {
                                let p_loc = self.spans.loc(other.span());
                                (
                                    pattern::Pattern::Expression {
                                        loc: p_loc.dupe(),
                                        inner: Arc::new(literal::make_null_literal_expr(p_loc)),
                                    },
                                    None,
                                )
                            }
                        },
                    };
                    properties.push(pattern::object::Property::NormalProperty(
                        pattern::object::NormalProperty {
                            loc: self.spans.loc(prop_prop.span),
                            key: self.convert_pattern_object_key(&prop_prop.name),
                            pattern: inner_pat,
                            default,
                            shorthand: false,
                        },
                    ));
                }
            }
        }
        if let Some(rest) = &obj.rest {
            properties.push(pattern::object::Property::RestElement(
                pattern::RestElement {
                    loc: self.spans.loc(rest.span),
                    argument: self.convert_assignment_target(&rest.target),
                    comments: None,
                },
            ));
        }
        pattern::Pattern::Object {
            loc,
            inner: Arc::new(pattern::Object {
                properties: Arc::from(properties),
                annot: types::AnnotationOrHint::Missing(self.spans.point_loc(obj.span.end)),
                optional: false,
                comments: None,
            }),
        }
    }

    pub fn convert_formal_parameters(
        &self,
        this_param: Option<&oxc::TSThisParameter<'_>>,
        params: &oxc::FormalParameters<'_>,
    ) -> ast::function::Params<Loc, Loc> {
        let this_ = this_param.map(|tp| {
            let annot = tp.type_annotation.as_deref().map_or_else(
                || types::Annotation {
                    loc: self.spans.loc(tp.span),
                    annotation: types::Type::new(types::TypeInner::Any {
                        loc: self.spans.loc(tp.span),
                        comments: None,
                    }),
                },
                |a| self.convert_type_annotation(a),
            );
            ast::function::ThisParam {
                loc: self.spans.loc(tp.span),
                annot,
                comments: None,
            }
        });
        let items: Arc<[_]> = params
            .items
            .iter()
            .map(|p| {
                let loc = self.spans.loc(p.span);
                let is_param_prop = p.accessibility.is_some() || p.readonly || p.r#override;
                if is_param_prop && let oxc::BindingPattern::BindingIdentifier(id) = &p.pattern {
                    let decl_start = self.start_after_decorators(p.span, &p.decorators);
                    let key = ast::expression::object::Key::Identifier(
                        self.convert_binding_identifier_with_comments(id),
                    );
                    let value = match p.initializer.as_deref() {
                        Some(init) => {
                            ast::class::property::Value::Initialized(self.convert_expression(init))
                        }
                        None => ast::class::property::Value::Uninitialized,
                    };
                    let annot = self
                        .convert_type_annotation_or_hint(p.type_annotation.as_deref(), p.span.end);
                    let variance = self.make_variance(decl_start, p.readonly, false);
                    let ts_accessibility = p
                        .accessibility
                        .map(|acc| self.convert_ts_accessibility(acc, decl_start));
                    let decorators = p
                        .decorators
                        .iter()
                        .map(|d| ast::class::Decorator {
                            loc: self.spans.loc(d.span),
                            expression: self.convert_expression(&d.expression),
                            comments: self.leading_comments_for(d.span.start),
                        })
                        .collect();
                    return ast::function::Param::ParamProperty {
                        loc: loc.dupe(),
                        property: ast::class::Property {
                            loc,
                            key,
                            value,
                            annot,
                            static_: false,
                            override_: p.r#override,
                            optional: p.optional,
                            definite: false,
                            variance,
                            ts_accessibility,
                            decorators,
                            comments: self.leading_comments_for(decl_start),
                        },
                    };
                }
                let argument = self.convert_binding_pattern(
                    &p.pattern,
                    p.type_annotation.as_deref(),
                    p.optional,
                );
                let default = p
                    .initializer
                    .as_deref()
                    .map(|init| self.convert_expression(init));
                ast::function::Param::RegularParam {
                    loc,
                    argument,
                    default,
                }
            })
            .collect();
        let rest = params.rest.as_deref().map(|r| ast::function::RestParam {
            loc: self.spans.loc(r.span),
            argument: self.convert_binding_pattern(
                &r.rest.argument,
                r.type_annotation.as_deref(),
                false,
            ),
            comments: self.leading_comments_for(r.span.start),
        });
        ast::function::Params {
            loc: self.spans.loc(params.span),
            this_,
            params: items,
            rest,
            comments: None,
        }
    }

    pub fn convert_function(&self, f: &oxc::Function<'_>) -> ast::function::Function<Loc, Loc> {
        let body = match &f.body {
            Some(b) => ast::function::Body::BodyBlock(self.convert_function_body(b)),
            None => {
                let loc = self.spans.point_loc(f.span.end);
                ast::function::Body::BodyBlock((
                    loc,
                    ast::statement::Block {
                        body: Arc::from([]),
                        comments: None,
                    },
                ))
            }
        };
        let sig_end = f
            .return_type
            .as_deref()
            .map_or(f.params.span.end, |rt| rt.span.end);
        ast::function::Function {
            id: f
                .id
                .as_ref()
                .map(|id| literal::convert_binding_identifier(&self.spans, id)),
            params: self.convert_formal_parameters(f.this_param.as_deref(), &f.params),
            body,
            async_: f.r#async,
            generator: f.generator,
            effect_: if f.r#type == oxc::FunctionType::FlowHookDeclaration {
                ast::function::Effect::Hook
            } else {
                ast::function::Effect::Arbitrary
            },
            predicate: None,
            return_: self
                .convert_return_type_annotation(f.return_type.as_deref(), f.params.span.end),
            tparams: f
                .type_parameters
                .as_deref()
                .map(|tp| self.convert_type_params(tp)),
            comments: self.comments_for(f.span),
            sig_loc: self
                .spans
                .loc(flow_oxc_span::Span::new(f.span.start, sig_end)),
        }
    }

    pub fn convert_arrow_function(
        &self,
        arrow: &oxc::ArrowFunctionExpression<'_>,
    ) -> ast::function::Function<Loc, Loc> {
        let body = match &arrow.body {
            oxc::ArrowFunctionBody::FunctionBody(b) => {
                ast::function::Body::BodyBlock(self.convert_function_body(b))
            }
            other => match other.as_expression() {
                Some(expr) => ast::function::Body::BodyExpression(self.convert_expression(expr)),
                None => ast::function::Body::BodyExpression(literal::make_null_literal_expr(
                    self.spans.loc(other.span()),
                )),
            },
        };
        let sig_end = arrow
            .return_type
            .as_deref()
            .map_or(arrow.params.span.end, |rt| rt.span.end);
        ast::function::Function {
            id: None,
            params: self.convert_formal_parameters(None, &arrow.params),
            body,
            async_: arrow.r#async,
            generator: false,
            effect_: ast::function::Effect::Arbitrary,
            predicate: None,
            return_: self.convert_return_type_annotation(
                arrow.return_type.as_deref(),
                arrow.params.span.end,
            ),
            tparams: arrow
                .type_parameters
                .as_deref()
                .map(|tp| self.convert_type_params(tp)),
            comments: self.comments_for(arrow.span),
            sig_loc: self
                .spans
                .loc(flow_oxc_span::Span::new(arrow.span.start, sig_end)),
        }
    }
}
