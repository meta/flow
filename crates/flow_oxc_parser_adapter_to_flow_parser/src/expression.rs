/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Conversion of JavaScript, TypeScript, and Flow expression AST nodes from
//! `flow_oxc_ast` into `flow_parser::ast::expression`.

use std::sync::Arc;

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_oxc_ast::ast as oxc;
use flow_oxc_span::GetSpan;
use flow_oxc_syntax::operator as oxc_op;
use flow_parser::ast;
use flow_parser::ast::expression as expr;
use flow_parser::ast::types;
use flow_parser::loc::Loc;

use crate::Converter;
use crate::literal;

impl<'a> Converter<'a> {
    pub fn convert_expression(&self, e: &oxc::Expression<'_>) -> expr::Expression<Loc, Loc> {
        let loc = self.spans.loc(e.span());
        let inner = match e {
            oxc::Expression::BooleanLiteral(b) => expr::ExpressionInner::BooleanLiteral {
                loc,
                inner: Arc::new(literal::convert_boolean_literal(b)),
            },
            oxc::Expression::NullLiteral(_) => expr::ExpressionInner::NullLiteral {
                loc,
                inner: Arc::new(None),
            },
            oxc::Expression::NumericLiteral(n) => expr::ExpressionInner::NumberLiteral {
                loc,
                inner: Arc::new(literal::convert_numeric_literal(&self.spans, n)),
            },
            oxc::Expression::BigIntLiteral(b) => expr::ExpressionInner::BigIntLiteral {
                loc,
                inner: Arc::new(literal::convert_bigint_literal(&self.spans, b)),
            },
            oxc::Expression::RegExpLiteral(r) => expr::ExpressionInner::RegExpLiteral {
                loc,
                inner: Arc::new(literal::convert_regexp_literal(&self.spans, r)),
            },
            oxc::Expression::StringLiteral(s) => {
                let lit = literal::convert_string_literal(&self.spans, s);
                if let Some(prefix) = &self.module_ref_prefix
                    && lit.value.starts_with(prefix.as_str())
                {
                    expr::ExpressionInner::ModuleRefLiteral {
                        loc: loc.dupe(),
                        inner: Arc::new(ast::ModuleRefLiteral {
                            value: lit.value,
                            require_loc: loc,
                            def_loc_opt: None,
                            prefix_len: prefix.len(),
                            raw: lit.raw,
                            comments: None,
                        }),
                    }
                } else {
                    expr::ExpressionInner::StringLiteral {
                        loc,
                        inner: Arc::new(lit),
                    }
                }
            }
            oxc::Expression::TemplateLiteral(tpl) => expr::ExpressionInner::TemplateLiteral {
                loc,
                inner: Arc::new(self.convert_template_literal(tpl)),
            },
            oxc::Expression::Identifier(id) => expr::ExpressionInner::Identifier {
                loc,
                inner: self.convert_identifier_reference_with_comments(id),
            },
            oxc::Expression::Super(_) => expr::ExpressionInner::Super {
                loc,
                inner: Arc::new(expr::Super { comments: None }),
            },
            oxc::Expression::ThisExpression(_) => expr::ExpressionInner::This {
                loc,
                inner: Arc::new(expr::This {
                    comments: self.leading_comments_for(e.span().start),
                }),
            },
            oxc::Expression::ArrayExpression(arr) => self.convert_array_expression(arr),
            oxc::Expression::ObjectExpression(obj) => expr::ExpressionInner::Object {
                loc,
                inner: Arc::new(self.convert_object_expression(obj)),
            },
            oxc::Expression::ArrowFunctionExpression(arrow) => {
                expr::ExpressionInner::ArrowFunction {
                    loc,
                    inner: Arc::new(self.convert_arrow_function(arrow)),
                }
            }
            oxc::Expression::FunctionExpression(f) => expr::ExpressionInner::Function {
                loc,
                inner: Arc::new(self.convert_function(f)),
            },
            oxc::Expression::AssignmentExpression(assign) => expr::ExpressionInner::Assignment {
                loc,
                inner: Arc::new(expr::Assignment {
                    operator: convert_assignment_operator(assign.operator),
                    left: self.convert_assignment_target(&assign.left),
                    right: self.convert_expression(&assign.right),
                    comments: self.leading_comments_for(assign.span.start),
                }),
            },
            oxc::Expression::AwaitExpression(aw) => expr::ExpressionInner::Unary {
                loc,
                inner: Arc::new(expr::Unary {
                    operator: expr::UnaryOperator::Await,
                    argument: self.convert_expression(&aw.argument),
                    comments: None,
                }),
            },
            oxc::Expression::UnaryExpression(u) => expr::ExpressionInner::Unary {
                loc,
                inner: Arc::new(expr::Unary {
                    operator: convert_unary_operator(u.operator),
                    argument: self.convert_expression(&u.argument),
                    comments: None,
                }),
            },
            oxc::Expression::UpdateExpression(u) => expr::ExpressionInner::Update {
                loc,
                inner: Arc::new(expr::Update {
                    operator: match u.operator {
                        oxc_op::UpdateOperator::Increment => expr::UpdateOperator::Increment,
                        oxc_op::UpdateOperator::Decrement => expr::UpdateOperator::Decrement,
                    },
                    argument: self.convert_simple_assignment_target_as_expr(&u.argument),
                    prefix: u.prefix,
                    comments: None,
                }),
            },
            oxc::Expression::BinaryExpression(bin) => expr::ExpressionInner::Binary {
                loc,
                inner: Arc::new(expr::Binary {
                    operator: convert_binary_operator(bin.operator),
                    left: self.convert_expression(&bin.left),
                    right: self.convert_expression(&bin.right),
                    comments: None,
                }),
            },
            oxc::Expression::LogicalExpression(log) => expr::ExpressionInner::Logical {
                loc,
                inner: Arc::new(expr::Logical {
                    operator: match log.operator {
                        oxc_op::LogicalOperator::Or => expr::LogicalOperator::Or,
                        oxc_op::LogicalOperator::And => expr::LogicalOperator::And,
                        oxc_op::LogicalOperator::Coalesce => expr::LogicalOperator::NullishCoalesce,
                    },
                    left: self.convert_expression(&log.left),
                    right: self.convert_expression(&log.right),
                    comments: None,
                }),
            },
            oxc::Expression::ConditionalExpression(cond) => expr::ExpressionInner::Conditional {
                loc,
                inner: Arc::new(expr::Conditional {
                    test: self.convert_expression(&cond.test),
                    consequent: self.convert_expression(&cond.consequent),
                    alternate: self.convert_expression(&cond.alternate),
                    comments: None,
                }),
            },
            oxc::Expression::SequenceExpression(seq) => expr::ExpressionInner::Sequence {
                loc,
                inner: Arc::new(expr::Sequence {
                    expressions: seq
                        .expressions
                        .iter()
                        .map(|e| self.convert_expression(e))
                        .collect(),
                    comments: None,
                }),
            },
            oxc::Expression::YieldExpression(y) => expr::ExpressionInner::Yield {
                loc: loc.dupe(),
                inner: Arc::new(expr::Yield {
                    argument: y.argument.as_ref().map(|e| self.convert_expression(e)),
                    comments: None,
                    delegate: y.delegate,
                    result_out: loc,
                }),
            },
            oxc::Expression::CallExpression(call) => self.convert_call_expression(call, false).0,
            oxc::Expression::NewExpression(new_expr) => {
                let args_search_start = new_expr
                    .type_arguments
                    .as_deref()
                    .map_or_else(|| new_expr.callee.span().end, |a| a.span.end);
                let lparen = crate::span::find_token_byte(
                    self.spans.source_text(),
                    args_search_start,
                    new_expr.span.end,
                    b'(',
                );
                let arguments = if let Some(lparen) = lparen {
                    Some(self.convert_arg_list(
                        flow_oxc_span::Span::new(lparen, new_expr.span.end),
                        &new_expr.arguments,
                    ))
                } else if !new_expr.arguments.is_empty() {
                    Some(self.convert_arg_list(new_expr.span, &new_expr.arguments))
                } else {
                    None
                };
                expr::ExpressionInner::New {
                    loc,
                    inner: Arc::new(expr::New {
                        callee: self.convert_expression(&new_expr.callee),
                        targs: new_expr
                            .type_arguments
                            .as_deref()
                            .map(|a| self.convert_call_type_args(a)),
                        arguments,
                        comments: None,
                    }),
                }
            }
            oxc::Expression::ChainExpression(chain) => {
                return self.convert_chain_element(&chain.expression);
            }
            oxc::Expression::ComputedMemberExpression(m) => {
                return self.convert_computed_member(m);
            }
            oxc::Expression::StaticMemberExpression(m) => {
                return self.convert_static_member(m);
            }
            oxc::Expression::PrivateFieldExpression(m) => {
                return self.convert_private_field(m);
            }
            oxc::Expression::PrivateInExpression(pin) => expr::ExpressionInner::Binary {
                loc,
                inner: Arc::new(expr::Binary {
                    operator: expr::BinaryOperator::In,
                    left: expr::Expression::new(expr::ExpressionInner::Identifier {
                        loc: self.spans.loc(pin.left.span),
                        inner: literal::make_identifier(
                            self.spans.loc(pin.left.span),
                            &format!("#{}", pin.left.name.as_str()),
                        ),
                    }),
                    right: self.convert_expression(&pin.right),
                    comments: None,
                }),
            },
            oxc::Expression::TaggedTemplateExpression(tt) => {
                expr::ExpressionInner::TaggedTemplate {
                    loc,
                    inner: Arc::new(expr::TaggedTemplate {
                        tag: self.convert_expression(&tt.tag),
                        targs: tt
                            .type_arguments
                            .as_deref()
                            .map(|a| self.convert_call_type_args(a)),
                        quasi: (
                            self.spans.loc(tt.quasi.span),
                            self.convert_template_literal(&tt.quasi),
                        ),
                        comments: None,
                    }),
                }
            }
            oxc::Expression::ImportExpression(imp) => expr::ExpressionInner::Import {
                loc,
                inner: Arc::new(expr::Import {
                    argument: self.convert_expression(&imp.source),
                    options: imp.options.as_ref().map(|o| self.convert_expression(o)),
                    phase: imp.phase.and_then(convert_import_phase),
                    comments: None,
                }),
            },
            oxc::Expression::ImportMeta(im) => expr::ExpressionInner::MetaProperty {
                loc: loc.dupe(),
                inner: Arc::new(expr::MetaProperty {
                    meta: literal::make_identifier(self.spans.point_loc(im.span.start), "import"),
                    property: literal::make_identifier(self.spans.point_loc(im.span.end), "meta"),
                    comments: None,
                }),
            },
            oxc::Expression::NewTarget(nt) => expr::ExpressionInner::MetaProperty {
                loc: loc.dupe(),
                inner: Arc::new(expr::MetaProperty {
                    meta: literal::make_identifier(self.spans.point_loc(nt.span.start), "new"),
                    property: literal::make_identifier(self.spans.point_loc(nt.span.end), "target"),
                    comments: None,
                }),
            },
            oxc::Expression::ParenthesizedExpression(p) => {
                return self.convert_expression(&p.expression);
            }
            oxc::Expression::TSAsExpression(as_expr) => {
                return self.convert_ts_as_expression(as_expr);
            }
            oxc::Expression::TSSatisfiesExpression(sat) => {
                return self.convert_ts_satisfies_expression(sat);
            }
            oxc::Expression::TSTypeAssertion(ta) => {
                return self.convert_ts_type_assertion(ta);
            }
            oxc::Expression::TSNonNullExpression(nn) => {
                return self.convert_ts_non_null_expression(nn);
            }
            oxc::Expression::TSInstantiationExpression(inst) => {
                return self.convert_expression(&inst.expression);
            }
            oxc::Expression::FlowTypeCastExpression(tc) => expr::ExpressionInner::TypeCast {
                loc,
                inner: Arc::new(expr::TypeCast {
                    expression: self.convert_expression(&tc.expression),
                    annot: self.convert_type_annotation(&tc.type_annotation),
                    comments: None,
                }),
            },
            oxc::Expression::FlowRecordExpression(rec) => expr::ExpressionInner::Record {
                loc,
                inner: Arc::new(expr::Record {
                    constructor: self.convert_expression(&rec.constructor),
                    targs: rec
                        .type_arguments
                        .as_deref()
                        .map(|a| self.convert_call_type_args(a)),
                    properties: (
                        self.spans.loc(rec.properties.span),
                        self.convert_object_expression(&rec.properties),
                    ),
                    comments: None,
                }),
            },
            oxc::Expression::JSXElement(el) => {
                return self.convert_jsx_element_expr(el);
            }
            oxc::Expression::JSXFragment(frag) => {
                return self.convert_jsx_fragment_expr(frag);
            }
            oxc::Expression::ClassExpression(cls) => {
                return self.convert_class_expression(cls);
            }
            oxc::Expression::FlowMatchExpression(m) => {
                return self.convert_flow_match_expression(m);
            }
            oxc::Expression::V8IntrinsicExpression(v8) => expr::ExpressionInner::Identifier {
                loc,
                inner: literal::convert_identifier_name(&self.spans, &v8.name),
            },
        };
        expr::Expression::new(inner)
    }

    pub fn convert_ts_as_expression(
        &self,
        as_expr: &oxc::TSAsExpression<'_>,
    ) -> expr::Expression<Loc, Loc> {
        let loc = self.spans.loc(as_expr.span);
        if let oxc::TSType::TSTypeReference(tr) = &as_expr.type_annotation
            && tr.type_arguments.is_none()
            && let oxc::TSTypeName::IdentifierReference(id) = &tr.type_name
            && id.name.as_str() == "const"
        {
            return expr::Expression::new(expr::ExpressionInner::AsConstExpression {
                loc,
                inner: Arc::new(expr::AsConstExpression {
                    expression: self.convert_expression(&as_expr.expression),
                    comments: None,
                }),
            });
        }
        expr::Expression::new(expr::ExpressionInner::AsExpression {
            loc,
            inner: Arc::new(expr::AsExpression {
                expression: self.convert_expression(&as_expr.expression),
                annot: types::Annotation {
                    loc: self.spans.loc(as_expr.type_annotation.span()),
                    annotation: self.convert_type(&as_expr.type_annotation),
                },
                comments: None,
            }),
        })
    }

    pub fn convert_ts_satisfies_expression(
        &self,
        sat: &oxc::TSSatisfiesExpression<'_>,
    ) -> expr::Expression<Loc, Loc> {
        let loc = self.spans.loc(sat.span);
        expr::Expression::new(expr::ExpressionInner::TSSatisfies {
            loc,
            inner: Arc::new(expr::TSSatisfies {
                expression: self.convert_expression(&sat.expression),
                annot: types::Annotation {
                    loc: self.spans.loc(sat.type_annotation.span()),
                    annotation: self.convert_type(&sat.type_annotation),
                },
                comments: None,
            }),
        })
    }

    pub fn convert_ts_type_assertion(
        &self,
        ta: &oxc::TSTypeAssertion<'_>,
    ) -> expr::Expression<Loc, Loc> {
        let loc = self.spans.loc(ta.span);
        expr::Expression::new(expr::ExpressionInner::AsExpression {
            loc,
            inner: Arc::new(expr::AsExpression {
                expression: self.convert_expression(&ta.expression),
                annot: types::Annotation {
                    loc: self.spans.loc(ta.type_annotation.span()),
                    annotation: self.convert_type(&ta.type_annotation),
                },
                comments: None,
            }),
        })
    }

    pub fn convert_ts_non_null_expression(
        &self,
        nn: &oxc::TSNonNullExpression<'_>,
    ) -> expr::Expression<Loc, Loc> {
        let loc = self.spans.loc(nn.span);
        expr::Expression::new(expr::ExpressionInner::Unary {
            loc,
            inner: Arc::new(expr::Unary {
                operator: expr::UnaryOperator::Nonnull,
                argument: self.convert_expression(&nn.expression),
                comments: self.leading_comments_for(nn.span.start),
            }),
        })
    }

    fn convert_array_expression(
        &self,
        arr: &oxc::ArrayExpression<'_>,
    ) -> expr::ExpressionInner<Loc, Loc> {
        let loc = self.spans.loc(arr.span);
        let elements: Arc<[_]> = arr
            .elements
            .iter()
            .map(|el| match el {
                oxc::ArrayExpressionElement::SpreadElement(spread) => {
                    expr::ArrayElement::Spread(expr::SpreadElement {
                        loc: self.spans.loc(spread.span),
                        argument: self.convert_expression(&spread.argument),
                        comments: None,
                    })
                }
                oxc::ArrayExpressionElement::Elision(hole) => {
                    expr::ArrayElement::Hole(self.spans.loc(hole.span))
                }
                other => match other.as_expression() {
                    Some(e) => expr::ArrayElement::Expression(self.convert_expression(e)),
                    None => expr::ArrayElement::Hole(self.spans.loc(other.span())),
                },
            })
            .collect();
        let trailing_comma = match arr.elements.last() {
            None | Some(oxc::ArrayExpressionElement::Elision(_)) => false,
            Some(last) => {
                let mut pos = last.span().end;
                let end = arr.span.end.saturating_sub(1);
                let source = self.spans.source_text();
                // `preserve_parens: false` drops outer parens from `last.span()`,
                // so skip closing `)` tokens before checking for a trailing comma.
                loop {
                    pos = crate::span::skip_ws_and_comments(source, pos);
                    if pos >= end {
                        break false;
                    }
                    let byte = source.as_bytes().get(pos as usize);
                    if byte == Some(&b')') {
                        pos += 1;
                    } else {
                        break byte == Some(&b',');
                    }
                }
            }
        };
        expr::ExpressionInner::Array {
            loc,
            inner: Arc::new(expr::Array {
                elements,
                trailing_comma,
                comments: None,
            }),
        }
    }

    pub fn convert_object_expression(
        &self,
        obj: &oxc::ObjectExpression<'_>,
    ) -> expr::Object<Loc, Loc> {
        let properties: Arc<[_]> = obj
            .properties
            .iter()
            .map(|prop| match prop {
                oxc::ObjectPropertyKind::ObjectProperty(p) => {
                    expr::object::Property::NormalProperty(expr::object::NormalProperty::Init {
                        loc: self.spans.loc(p.span),
                        key: self.convert_object_property_key_with_leading(&p.key, p.span.start),
                        value: self.convert_expression(&p.value),
                        shorthand: p.shorthand,
                    })
                }
                oxc::ObjectPropertyKind::MethodProperty(m) => {
                    let loc = self.spans.loc(m.span);
                    let key = self.convert_object_property_key_with_leading(&m.key, m.span.start);
                    let mut func = self.convert_function(&m.value);
                    if m.kind == oxc::ObjectMethodKind::Method {
                        func.comments = self.comments_for(m.span);
                    }
                    let value = (self.spans.loc(m.value.span), func);
                    let normal = match m.kind {
                        oxc::ObjectMethodKind::Method => {
                            expr::object::NormalProperty::Method { loc, key, value }
                        }
                        oxc::ObjectMethodKind::Get => expr::object::NormalProperty::Get {
                            loc,
                            key,
                            value,
                            comments: self.comments_for(m.span),
                        },
                        oxc::ObjectMethodKind::Set => expr::object::NormalProperty::Set {
                            loc,
                            key,
                            value,
                            comments: self.comments_for(m.span),
                        },
                    };
                    expr::object::Property::NormalProperty(normal)
                }
                oxc::ObjectPropertyKind::SpreadProperty(s) => {
                    expr::object::Property::SpreadProperty(expr::object::SpreadProperty {
                        loc: self.spans.loc(s.span),
                        argument: self.convert_expression(&s.argument),
                        comments: None,
                    })
                }
            })
            .collect();
        expr::Object {
            properties,
            comments: None,
        }
    }

    pub fn convert_object_property_key(
        &self,
        key: &oxc::PropertyKey<'_>,
    ) -> expr::object::Key<Loc, Loc> {
        self.convert_object_property_key_with_leading(key, key.span().start)
    }

    pub fn convert_object_property_key_with_leading(
        &self,
        key: &oxc::PropertyKey<'_>,
        leading_start: u32,
    ) -> expr::object::Key<Loc, Loc> {
        match key {
            oxc::PropertyKey::StaticIdentifier(id) => {
                expr::object::Key::Identifier(self.convert_identifier_name_with_comments(id))
            }
            oxc::PropertyKey::StaticStringLiteral(s) => {
                let mut lit = literal::convert_string_literal(&self.spans, s);
                lit.comments = self.leading_comments_for(s.span.start);
                expr::object::Key::StringLiteral((self.spans.loc(s.span), lit))
            }
            oxc::PropertyKey::StaticNumericLiteral(n) => {
                let mut lit = literal::convert_numeric_literal(&self.spans, n);
                lit.comments = self.leading_comments_for(n.span.start);
                expr::object::Key::NumberLiteral((self.spans.loc(n.span), lit))
            }
            oxc::PropertyKey::StaticBigIntLiteral(b) => {
                let mut lit = literal::convert_bigint_literal(&self.spans, b);
                lit.comments = self.leading_comments_for(b.span.start);
                expr::object::Key::BigIntLiteral((self.spans.loc(b.span), lit))
            }
            oxc::PropertyKey::PrivateIdentifier(p) => {
                expr::object::Key::PrivateName(self.convert_private_identifier_with_comments(p))
            }
            other => {
                let e = match other.as_expression() {
                    Some(e) => self.convert_expression(e),
                    None => literal::make_null_literal_expr(self.spans.loc(other.span())),
                };
                let source = self.spans.source_text();
                let lbrack_start =
                    crate::span::find_token_byte(source, leading_start, other.span().start, b'[')
                        .unwrap_or(leading_start);
                let mut after_expr = crate::span::skip_ws_and_comments(source, other.span().end);
                while source.as_bytes().get(after_expr as usize) == Some(&b')') {
                    after_expr = crate::span::skip_ws_and_comments(source, after_expr + 1);
                }
                let computed_span = if source.as_bytes().get(after_expr as usize) == Some(&b']')
                    && source.as_bytes().get(lbrack_start as usize) == Some(&b'[')
                {
                    flow_oxc_span::Span::new(lbrack_start, after_expr + 1)
                } else {
                    other.span()
                };
                expr::object::Key::Computed(ast::ComputedKey {
                    loc: self.spans.loc(computed_span),
                    expression: e,
                    comments: self.leading_comments_for(lbrack_start),
                })
            }
        }
    }

    pub fn convert_template_literal(
        &self,
        tpl: &oxc::TemplateLiteral<'_>,
    ) -> expr::TemplateLiteral<Loc, Loc> {
        let quasis = tpl
            .quasis
            .iter()
            .map(|q| expr::template_literal::Element {
                loc: self.spans.loc(q.span),
                value: expr::template_literal::Value {
                    raw: FlowSmolStr::new(q.value.raw.as_str()),
                    cooked: q.value.cooked.map_or_else(
                        || FlowSmolStr::new(q.value.raw.as_str()),
                        literal::js_str_to_smol,
                    ),
                },
                tail: q.tail,
            })
            .collect();
        let expressions = tpl
            .expressions
            .iter()
            .map(|e| self.convert_expression(e))
            .collect();
        expr::TemplateLiteral {
            quasis,
            expressions,
            comments: None,
        }
    }

    fn convert_arg_list(
        &self,
        span: flow_oxc_span::Span,
        args: &[oxc::Argument<'_>],
    ) -> expr::ArgList<Loc, Loc> {
        let arguments = args
            .iter()
            .map(|arg| match arg {
                oxc::Argument::SpreadElement(spread) => {
                    expr::ExpressionOrSpread::Spread(expr::SpreadElement {
                        loc: self.spans.loc(spread.span),
                        argument: self.convert_expression(&spread.argument),
                        comments: None,
                    })
                }
                other => match other.as_expression() {
                    Some(e) => expr::ExpressionOrSpread::Expression(self.convert_expression(e)),
                    None => expr::ExpressionOrSpread::Expression(literal::make_null_literal_expr(
                        self.spans.loc(other.span()),
                    )),
                },
            })
            .collect();
        expr::ArgList {
            loc: self.spans.loc(span),
            arguments,
            comments: None,
        }
    }

    fn convert_chain_base(
        &self,
        e: &oxc::Expression<'_>,
        optional: bool,
        in_chain: bool,
    ) -> (expr::Expression<Loc, Loc>, bool, Option<Loc>) {
        if !in_chain {
            return (self.convert_expression(e), false, None);
        }
        if !optional && let oxc::Expression::TSNonNullExpression(nn) = e {
            let (inner, inner_has_optional) = self.convert_expr_in_chain(&nn.expression);
            if inner_has_optional {
                return (inner, true, Some(self.spans.loc(nn.span)));
            }
            let loc = self.spans.loc(nn.span);
            let unary = expr::Expression::new(expr::ExpressionInner::Unary {
                loc,
                inner: Arc::new(expr::Unary {
                    operator: expr::UnaryOperator::Nonnull,
                    argument: inner,
                    comments: None,
                }),
            });
            return (unary, false, None);
        }
        let (base, base_has_optional) = self.convert_expr_in_chain(e);
        (base, base_has_optional, None)
    }

    fn convert_call_expression(
        &self,
        call: &oxc::CallExpression<'_>,
        in_chain: bool,
    ) -> (expr::ExpressionInner<Loc, Loc>, bool) {
        let loc = self.spans.loc(call.span);
        let (callee, callee_has_optional, assert_nonnull_loc) =
            self.convert_chain_base(&call.callee, call.optional, in_chain);
        let args_search_start = call
            .type_arguments
            .as_deref()
            .map_or_else(|| call.callee.span().end, |a| a.span.end);
        let args_span = crate::span::find_token_byte(
            self.spans.source_text(),
            args_search_start,
            call.span.end,
            b'(',
        )
        .map_or(call.span, |lparen| {
            flow_oxc_span::Span::new(lparen, call.span.end)
        });
        let call_node = expr::Call {
            callee,
            targs: call
                .type_arguments
                .as_deref()
                .map(|a| self.convert_call_type_args(a)),
            arguments: self.convert_arg_list(args_span, &call.arguments),
            comments: None,
        };
        if call.optional || callee_has_optional {
            let optional = if call.optional {
                expr::OptionalCallKind::Optional
            } else if let Some(assertion_loc) = assert_nonnull_loc {
                expr::OptionalCallKind::AssertNonnull { assertion_loc }
            } else {
                expr::OptionalCallKind::NonOptional
            };
            (
                expr::ExpressionInner::OptionalCall {
                    loc: loc.dupe(),
                    inner: Arc::new(expr::OptionalCall {
                        call: call_node,
                        filtered_out: loc,
                        optional,
                    }),
                },
                true,
            )
        } else {
            (
                expr::ExpressionInner::Call {
                    loc,
                    inner: Arc::new(call_node),
                },
                false,
            )
        }
    }

    fn convert_chain_element(&self, elem: &oxc::ChainElement<'_>) -> expr::Expression<Loc, Loc> {
        match elem {
            oxc::ChainElement::CallExpression(call) => {
                expr::Expression::new(self.convert_call_expression(call, true).0)
            }
            oxc::ChainElement::TSNonNullExpression(nn) => {
                let loc = self.spans.loc(nn.span);
                expr::Expression::new(expr::ExpressionInner::Unary {
                    loc,
                    inner: Arc::new(expr::Unary {
                        operator: expr::UnaryOperator::Nonnull,
                        argument: self.convert_expr_in_chain(&nn.expression).0,
                        comments: None,
                    }),
                })
            }
            oxc::ChainElement::ComputedMemberExpression(m) => {
                self.convert_computed_member_inner(m, true).0
            }
            oxc::ChainElement::StaticMemberExpression(m) => {
                self.convert_static_member_inner(m, true).0
            }
            oxc::ChainElement::PrivateFieldExpression(m) => {
                self.convert_private_field_inner(m, true).0
            }
        }
    }

    fn convert_expr_in_chain(&self, e: &oxc::Expression<'_>) -> (expr::Expression<Loc, Loc>, bool) {
        match e {
            oxc::Expression::CallExpression(call) => {
                let (inner, has_optional) = self.convert_call_expression(call, true);
                (expr::Expression::new(inner), has_optional)
            }
            oxc::Expression::ComputedMemberExpression(m) => {
                self.convert_computed_member_inner(m, true)
            }
            oxc::Expression::StaticMemberExpression(m) => self.convert_static_member_inner(m, true),
            oxc::Expression::PrivateFieldExpression(m) => self.convert_private_field_inner(m, true),
            oxc::Expression::TSNonNullExpression(nn) => {
                let loc = self.spans.loc(nn.span);
                let (argument, has_optional) = self.convert_expr_in_chain(&nn.expression);
                (
                    expr::Expression::new(expr::ExpressionInner::Unary {
                        loc,
                        inner: Arc::new(expr::Unary {
                            operator: expr::UnaryOperator::Nonnull,
                            argument,
                            comments: None,
                        }),
                    }),
                    has_optional,
                )
            }
            other => (self.convert_expression(other), false),
        }
    }

    pub fn convert_computed_member(
        &self,
        m: &oxc::ComputedMemberExpression<'_>,
    ) -> expr::Expression<Loc, Loc> {
        self.convert_computed_member_inner(m, false).0
    }

    fn convert_computed_member_inner(
        &self,
        m: &oxc::ComputedMemberExpression<'_>,
        in_chain: bool,
    ) -> (expr::Expression<Loc, Loc>, bool) {
        let loc = self.spans.loc(m.span);
        let (object, obj_has_optional, assert_nonnull_loc) =
            self.convert_chain_base(&m.object, m.optional, in_chain);
        let member = expr::Member {
            object,
            property: expr::member::Property::PropertyExpression(
                self.convert_expression(&m.expression),
            ),
            comments: self.leading_comments_for(m.span.start),
        };
        self.wrap_member(
            loc,
            member,
            m.optional,
            obj_has_optional,
            assert_nonnull_loc,
        )
    }

    pub fn convert_static_member(
        &self,
        m: &oxc::StaticMemberExpression<'_>,
    ) -> expr::Expression<Loc, Loc> {
        self.convert_static_member_inner(m, false).0
    }

    fn convert_static_member_inner(
        &self,
        m: &oxc::StaticMemberExpression<'_>,
        in_chain: bool,
    ) -> (expr::Expression<Loc, Loc>, bool) {
        let loc = self.spans.loc(m.span);
        let (object, obj_has_optional, assert_nonnull_loc) =
            self.convert_chain_base(&m.object, m.optional, in_chain);
        let member = expr::Member {
            object,
            property: expr::member::Property::PropertyIdentifier(literal::convert_identifier_name(
                &self.spans,
                &m.property,
            )),
            comments: self.leading_comments_for(m.span.start),
        };
        self.wrap_member(
            loc,
            member,
            m.optional,
            obj_has_optional,
            assert_nonnull_loc,
        )
    }

    pub fn convert_private_field(
        &self,
        m: &oxc::PrivateFieldExpression<'_>,
    ) -> expr::Expression<Loc, Loc> {
        self.convert_private_field_inner(m, false).0
    }

    fn convert_private_field_inner(
        &self,
        m: &oxc::PrivateFieldExpression<'_>,
        in_chain: bool,
    ) -> (expr::Expression<Loc, Loc>, bool) {
        let loc = self.spans.loc(m.span);
        let (object, obj_has_optional, assert_nonnull_loc) =
            self.convert_chain_base(&m.object, m.optional, in_chain);
        let member = expr::Member {
            object,
            property: expr::member::Property::PropertyPrivateName(
                literal::convert_private_identifier(&self.spans, &m.field),
            ),
            comments: self.leading_comments_for(m.span.start),
        };
        self.wrap_member(
            loc,
            member,
            m.optional,
            obj_has_optional,
            assert_nonnull_loc,
        )
    }

    fn wrap_member(
        &self,
        loc: Loc,
        member: expr::Member<Loc, Loc>,
        optional: bool,
        base_has_optional: bool,
        assert_nonnull_loc: Option<Loc>,
    ) -> (expr::Expression<Loc, Loc>, bool) {
        if optional || base_has_optional {
            let opt_kind = if optional {
                expr::OptionalMemberKind::Optional
            } else if let Some(assertion_loc) = assert_nonnull_loc {
                expr::OptionalMemberKind::AssertNonnull { assertion_loc }
            } else {
                expr::OptionalMemberKind::NonOptional
            };
            (
                expr::Expression::new(expr::ExpressionInner::OptionalMember {
                    loc: loc.dupe(),
                    inner: Arc::new(expr::OptionalMember {
                        member,
                        filtered_out: loc,
                        optional: opt_kind,
                    }),
                }),
                true,
            )
        } else {
            (
                expr::Expression::new(expr::ExpressionInner::Member {
                    loc,
                    inner: Arc::new(member),
                }),
                false,
            )
        }
    }
}

pub fn convert_import_phase(phase: oxc::ImportPhase) -> Option<ast::statement::ImportPhase> {
    match phase {
        oxc::ImportPhase::Source => None,
        oxc::ImportPhase::Defer => Some(ast::statement::ImportPhase::Defer),
    }
}

fn convert_unary_operator(op: oxc_op::UnaryOperator) -> expr::UnaryOperator {
    match op {
        oxc_op::UnaryOperator::UnaryNegation => expr::UnaryOperator::Minus,
        oxc_op::UnaryOperator::UnaryPlus => expr::UnaryOperator::Plus,
        oxc_op::UnaryOperator::LogicalNot => expr::UnaryOperator::Not,
        oxc_op::UnaryOperator::BitwiseNot => expr::UnaryOperator::BitNot,
        oxc_op::UnaryOperator::Typeof => expr::UnaryOperator::Typeof,
        oxc_op::UnaryOperator::Void => expr::UnaryOperator::Void,
        oxc_op::UnaryOperator::Delete => expr::UnaryOperator::Delete,
    }
}

fn convert_binary_operator(op: oxc_op::BinaryOperator) -> expr::BinaryOperator {
    match op {
        oxc_op::BinaryOperator::Equality => expr::BinaryOperator::Equal,
        oxc_op::BinaryOperator::Inequality => expr::BinaryOperator::NotEqual,
        oxc_op::BinaryOperator::StrictEquality => expr::BinaryOperator::StrictEqual,
        oxc_op::BinaryOperator::StrictInequality => expr::BinaryOperator::StrictNotEqual,
        oxc_op::BinaryOperator::LessThan => expr::BinaryOperator::LessThan,
        oxc_op::BinaryOperator::LessEqualThan => expr::BinaryOperator::LessThanEqual,
        oxc_op::BinaryOperator::GreaterThan => expr::BinaryOperator::GreaterThan,
        oxc_op::BinaryOperator::GreaterEqualThan => expr::BinaryOperator::GreaterThanEqual,
        oxc_op::BinaryOperator::ShiftLeft => expr::BinaryOperator::LShift,
        oxc_op::BinaryOperator::ShiftRight => expr::BinaryOperator::RShift,
        oxc_op::BinaryOperator::ShiftRightZeroFill => expr::BinaryOperator::RShift3,
        oxc_op::BinaryOperator::Addition => expr::BinaryOperator::Plus,
        oxc_op::BinaryOperator::Subtraction => expr::BinaryOperator::Minus,
        oxc_op::BinaryOperator::Multiplication => expr::BinaryOperator::Mult,
        oxc_op::BinaryOperator::Exponential => expr::BinaryOperator::Exp,
        oxc_op::BinaryOperator::Division => expr::BinaryOperator::Div,
        oxc_op::BinaryOperator::Remainder => expr::BinaryOperator::Mod,
        oxc_op::BinaryOperator::BitwiseOR => expr::BinaryOperator::BitOr,
        oxc_op::BinaryOperator::BitwiseXOR => expr::BinaryOperator::Xor,
        oxc_op::BinaryOperator::BitwiseAnd => expr::BinaryOperator::BitAnd,
        oxc_op::BinaryOperator::In => expr::BinaryOperator::In,
        oxc_op::BinaryOperator::Instanceof => expr::BinaryOperator::Instanceof,
    }
}

fn convert_assignment_operator(op: oxc_op::AssignmentOperator) -> Option<expr::AssignmentOperator> {
    match op {
        oxc_op::AssignmentOperator::Assign => None,
        oxc_op::AssignmentOperator::Addition => Some(expr::AssignmentOperator::PlusAssign),
        oxc_op::AssignmentOperator::Subtraction => Some(expr::AssignmentOperator::MinusAssign),
        oxc_op::AssignmentOperator::Multiplication => Some(expr::AssignmentOperator::MultAssign),
        oxc_op::AssignmentOperator::Exponential => Some(expr::AssignmentOperator::ExpAssign),
        oxc_op::AssignmentOperator::Division => Some(expr::AssignmentOperator::DivAssign),
        oxc_op::AssignmentOperator::Remainder => Some(expr::AssignmentOperator::ModAssign),
        oxc_op::AssignmentOperator::ShiftLeft => Some(expr::AssignmentOperator::LShiftAssign),
        oxc_op::AssignmentOperator::ShiftRight => Some(expr::AssignmentOperator::RShiftAssign),
        oxc_op::AssignmentOperator::ShiftRightZeroFill => {
            Some(expr::AssignmentOperator::RShift3Assign)
        }
        oxc_op::AssignmentOperator::BitwiseOR => Some(expr::AssignmentOperator::BitOrAssign),
        oxc_op::AssignmentOperator::BitwiseXOR => Some(expr::AssignmentOperator::BitXorAssign),
        oxc_op::AssignmentOperator::BitwiseAnd => Some(expr::AssignmentOperator::BitAndAssign),
        oxc_op::AssignmentOperator::LogicalNullish => Some(expr::AssignmentOperator::NullishAssign),
        oxc_op::AssignmentOperator::LogicalAnd => Some(expr::AssignmentOperator::AndAssign),
        oxc_op::AssignmentOperator::LogicalOr => Some(expr::AssignmentOperator::OrAssign),
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Deref;

    use flow_oxc_allocator::Allocator;
    use flow_oxc_parser::Parser;
    use flow_oxc_span::SourceType;

    use super::*;

    fn parse_flow_expr(src: &str) -> expr::Expression<Loc, Loc> {
        let allocator = Allocator::default();
        let st = SourceType::unambiguous().with_flow(true).with_jsx(true);
        let ret = Parser::new(&allocator, src, st).parse();
        assert!(
            ret.diagnostics.is_empty(),
            "unexpected diagnostics for `{src}`: {:?}",
            ret.diagnostics
        );
        let conv = Converter::new(src, None);
        let oxc::Statement::ExpressionStatement(es) = &ret.program.body[0] else {
            panic!("expected ExpressionStatement for `{src}`");
        };
        conv.convert_expression(&es.expression)
    }

    #[test]
    fn converts_operators_calls_members_and_optional_chains() {
        assert!(matches!(
            parse_flow_expr("a + b * c;").deref(),
            expr::ExpressionInner::Binary { .. }
        ));
        assert!(matches!(
            parse_flow_expr("(a ?? b) && c;").deref(),
            expr::ExpressionInner::Logical { .. }
        ));
        assert!(matches!(
            parse_flow_expr("a ? b : c;").deref(),
            expr::ExpressionInner::Conditional { .. }
        ));
        assert!(matches!(
            parse_flow_expr("foo<string, _>(1, ...xs);").deref(),
            expr::ExpressionInner::Call { .. }
        ));
        assert!(matches!(
            parse_flow_expr("a?.b?.[0]?.(1);").deref(),
            expr::ExpressionInner::OptionalCall { .. }
        ));
        assert!(matches!(
            parse_flow_expr("({ a: 1, b, m() {}, get x() {}, ...rest });").deref(),
            expr::ExpressionInner::Object { .. }
        ));
        assert!(matches!(
            parse_flow_expr("[1, , ...xs];").deref(),
            expr::ExpressionInner::Array { .. }
        ));
    }

    #[test]
    fn converts_flow_and_ts_expressions_and_destructuring() {
        assert!(matches!(
            parse_flow_expr("x as number;").deref(),
            expr::ExpressionInner::AsExpression { .. }
        ));
        assert!(matches!(
            parse_flow_expr("x as const;").deref(),
            expr::ExpressionInner::AsConstExpression { .. }
        ));
        assert!(matches!(
            parse_flow_expr("x satisfies Foo;").deref(),
            expr::ExpressionInner::TSSatisfies { .. }
        ));
        assert!(matches!(
            parse_flow_expr("x!;").deref(),
            expr::ExpressionInner::Unary { .. }
        ));
        assert!(matches!(
            parse_flow_expr("new Foo<string>(1, 2);").deref(),
            expr::ExpressionInner::New { .. }
        ));
        assert!(matches!(
            parse_flow_expr("tag<number>`hello ${x}`;").deref(),
            expr::ExpressionInner::TaggedTemplate { .. }
        ));
        assert!(matches!(
            parse_flow_expr("([a = 1, , ...rest] = xs);").deref(),
            expr::ExpressionInner::Assignment { .. }
        ));
        assert!(matches!(
            parse_flow_expr("({ a, b: c = 2, ...rest } = obj);").deref(),
            expr::ExpressionInner::Assignment { .. }
        ));
        assert!(matches!(
            parse_flow_expr("<T>(x: T, { y }: Obj, ...rest: Array<T>): T => x;").deref(),
            expr::ExpressionInner::ArrowFunction { .. }
        ));
    }

    #[test]
    fn optional_chain_keeps_prefix_before_first_optional_non_optional() {
        // `Object.entries(x).find(f)?.[1]` -> `OptionalMember(Call(Member(Call(Member(Object, entries), x), find), f), 1)`
        let e = parse_flow_expr("Object.entries(x).find(f)?.[1];");
        let expr::ExpressionInner::OptionalMember { inner: opt, .. } = e.deref() else {
            panic!("expected outer OptionalMember");
        };
        assert_eq!(opt.optional, expr::OptionalMemberKind::Optional);
        let expr::ExpressionInner::Call {
            inner: find_call, ..
        } = opt.member.object.deref()
        else {
            panic!(
                "expected plain Call before `?.`, got: {:?}",
                opt.member.object
            );
        };
        let expr::ExpressionInner::Member {
            inner: find_mem, ..
        } = find_call.callee.deref()
        else {
            panic!("expected plain Member `.find`");
        };
        let expr::ExpressionInner::Call {
            inner: entries_call,
            ..
        } = find_mem.object.deref()
        else {
            panic!("expected plain Call `Object.entries(x)`");
        };
        assert!(matches!(
            entries_call.callee.deref(),
            expr::ExpressionInner::Member { .. }
        ));

        // Non-null assertion before `?.` stays `Unary(Nonnull)` inside plain `Member`.
        let e = parse_flow_expr("a!.b?.c;");
        let expr::ExpressionInner::OptionalMember { inner: opt_c, .. } = e.deref() else {
            panic!("expected OptionalMember `?.c`");
        };
        let expr::ExpressionInner::Member { inner: mem_b, .. } = opt_c.member.object.deref() else {
            panic!("expected plain Member `a!.b`");
        };
        assert!(matches!(
            mem_b.object.deref(),
            expr::ExpressionInner::Unary { inner, .. }
                if inner.operator == expr::UnaryOperator::Nonnull
        ));

        // Non-null assertion after `?.` stays `OptionalMemberKind::AssertNonnull`.
        let e = parse_flow_expr("a?.b!.c;");
        let expr::ExpressionInner::OptionalMember { inner: opt_c, .. } = e.deref() else {
            panic!("expected OptionalMember `!.c`");
        };
        assert!(matches!(
            opt_c.optional,
            expr::OptionalMemberKind::AssertNonnull { .. }
        ));
        assert!(matches!(
            opt_c.member.object.deref(),
            expr::ExpressionInner::OptionalMember { inner, .. }
                if inner.optional == expr::OptionalMemberKind::Optional
        ));

        // Parenthesized optional chain does not bleed into following `.c` before `?.d`.
        let e = parse_flow_expr("(a?.b).c?.d;");
        let expr::ExpressionInner::OptionalMember { inner: opt_d, .. } = e.deref() else {
            panic!("expected OptionalMember `?.d`");
        };
        let expr::ExpressionInner::Member { inner: mem_c, .. } = opt_d.member.object.deref() else {
            panic!("expected plain Member `(a?.b).c`");
        };
        assert!(matches!(
            mem_c.object.deref(),
            expr::ExpressionInner::OptionalMember { .. }
        ));
    }
}
