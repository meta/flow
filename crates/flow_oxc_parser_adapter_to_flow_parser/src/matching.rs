/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Conversion of Flow `match` expression, `match` statement, and match pattern AST nodes
//! from `flow_oxc_ast` into `flow_parser::ast::{match_, match_pattern}`.

use std::sync::Arc;

use dupe::Dupe;
use flow_oxc_ast::ast as oxc;
use flow_oxc_span::GetSpan;
use flow_oxc_syntax::operator::UnaryOperator;
use flow_parser::ast;
use flow_parser::ast::expression as expr;
use flow_parser::ast::match_;
use flow_parser::ast::match_pattern as mp;
use flow_parser::loc::Loc;

use crate::Converter;
use crate::literal;

impl<'a> Converter<'a> {
    pub fn convert_flow_match_expression(
        &self,
        m: &oxc::FlowMatchExpression<'_>,
    ) -> expr::Expression<Loc, Loc> {
        let loc = self.spans.loc(m.span);
        let keyword_loc = self.spans.loc(flow_oxc_span::Span::sized(
            m.span.start,
            "match".len() as u32,
        ));
        let cases = m
            .cases
            .iter()
            .map(|c| match_::Case {
                loc: self.spans.loc(c.span),
                pattern: self.convert_flow_match_pattern(&c.pattern),
                body: self.convert_expression(&c.body),
                guard: c.guard.as_ref().map(|g| self.convert_expression(g)),
                comments: None,
                invalid_syntax: match_::InvalidSyntax {
                    invalid_prefix_case: None,
                    invalid_infix_colon: None,
                    invalid_suffix_semicolon: None,
                },
                case_match_root_loc: self.spans.point_loc(c.span.start),
            })
            .collect();
        expr::Expression::new(expr::ExpressionInner::Match {
            loc,
            inner: Arc::new(match_::Match {
                arg: self.convert_expression(&m.argument),
                cases,
                match_keyword_loc: keyword_loc,
                comments: None,
            }),
        })
    }

    pub fn convert_flow_match_statement(
        &self,
        m: &oxc::FlowMatchStatement<'_>,
    ) -> ast::statement::Statement<Loc, Loc> {
        let loc = self.spans.loc(m.span);
        let keyword_loc = self.spans.loc(flow_oxc_span::Span::sized(
            m.span.start,
            "match".len() as u32,
        ));
        let cases = m
            .cases
            .iter()
            .map(|c| match_::Case {
                loc: self.spans.loc(c.span),
                pattern: self.convert_flow_match_pattern(&c.pattern),
                body: self.convert_statement(&c.body),
                guard: c.guard.as_ref().map(|g| self.convert_expression(g)),
                comments: None,
                invalid_syntax: match_::InvalidSyntax {
                    invalid_prefix_case: None,
                    invalid_infix_colon: None,
                    invalid_suffix_semicolon: None,
                },
                case_match_root_loc: self.spans.point_loc(c.span.start),
            })
            .collect();
        ast::statement::Statement::new(ast::statement::StatementInner::Match {
            loc,
            inner: Arc::new(match_::Match {
                arg: self.convert_expression(&m.argument),
                cases,
                match_keyword_loc: keyword_loc,
                comments: None,
            }),
        })
    }

    pub fn convert_flow_match_pattern(
        &self,
        pat: &oxc::FlowMatchPattern<'_>,
    ) -> mp::MatchPattern<Loc, Loc> {
        let loc = self.spans.loc(pat.span());
        match pat {
            oxc::FlowMatchPattern::Wildcard(_) => mp::MatchPattern::WildcardPattern {
                loc,
                inner: Box::new(mp::WildcardPattern {
                    comments: None,
                    invalid_syntax_default_keyword: false,
                }),
            },
            oxc::FlowMatchPattern::NumericLiteral(n) => mp::MatchPattern::NumberPattern {
                loc,
                inner: Box::new(literal::convert_numeric_literal(&self.spans, n)),
            },
            oxc::FlowMatchPattern::BigIntLiteral(b) => mp::MatchPattern::BigIntPattern {
                loc,
                inner: Box::new(literal::convert_bigint_literal(&self.spans, b)),
            },
            oxc::FlowMatchPattern::StringLiteral(s) => mp::MatchPattern::StringPattern {
                loc,
                inner: Box::new(literal::convert_string_literal(&self.spans, s)),
            },
            oxc::FlowMatchPattern::BooleanLiteral(b) => mp::MatchPattern::BooleanPattern {
                loc,
                inner: Box::new(literal::convert_boolean_literal(b)),
            },
            oxc::FlowMatchPattern::NullLiteral(_) => mp::MatchPattern::NullPattern {
                loc,
                inner: Box::new(None),
            },
            oxc::FlowMatchPattern::UnaryExpression(u) => {
                let operator = match u.operator {
                    UnaryOperator::UnaryPlus => mp::unary_pattern::Operator::Plus,
                    _ => mp::unary_pattern::Operator::Minus,
                };
                let arg_loc = self.spans.loc(u.argument.span());
                let arg = match &u.argument {
                    oxc::Expression::BigIntLiteral(b) => {
                        mp::unary_pattern::Argument::BigIntLiteral(literal::convert_bigint_literal(
                            &self.spans,
                            b,
                        ))
                    }
                    oxc::Expression::NumericLiteral(n) => {
                        mp::unary_pattern::Argument::NumberLiteral(
                            literal::convert_numeric_literal(&self.spans, n),
                        )
                    }
                    _ => mp::unary_pattern::Argument::NumberLiteral(ast::NumberLiteral {
                        value: 0.0,
                        raw: flow_data_structure_wrapper::smol_str::FlowSmolStr::new("0"),
                        comments: None,
                    }),
                };
                mp::MatchPattern::UnaryPattern {
                    loc,
                    inner: Arc::new(mp::UnaryPattern {
                        operator,
                        argument: (arg_loc, arg),
                        comments: None,
                    }),
                }
            }
            oxc::FlowMatchPattern::Identifier(id) => mp::MatchPattern::IdentifierPattern {
                loc,
                inner: Box::new(literal::convert_identifier_reference(&self.spans, id)),
            },
            oxc::FlowMatchPattern::StaticMemberExpression(m) => mp::MatchPattern::MemberPattern {
                loc: loc.dupe(),
                inner: Arc::new(mp::MemberPattern {
                    loc,
                    base: self.convert_member_pattern_base(&m.object),
                    property: mp::member_pattern::Property::PropertyIdentifier(
                        literal::convert_identifier_name(&self.spans, &m.property),
                    ),
                    comments: None,
                }),
            },
            oxc::FlowMatchPattern::ComputedMemberExpression(m) => mp::MatchPattern::MemberPattern {
                loc: loc.dupe(),
                inner: Arc::new(mp::MemberPattern {
                    loc,
                    base: self.convert_member_pattern_base(&m.object),
                    property: match &m.expression {
                        oxc::Expression::StringLiteral(s) => {
                            mp::member_pattern::Property::PropertyString {
                                loc: self.spans.loc(s.span),
                                literal: literal::convert_string_literal(&self.spans, s),
                            }
                        }
                        oxc::Expression::NumericLiteral(n) => {
                            mp::member_pattern::Property::PropertyNumber {
                                loc: self.spans.loc(n.span),
                                literal: literal::convert_numeric_literal(&self.spans, n),
                            }
                        }
                        oxc::Expression::BigIntLiteral(b) => {
                            mp::member_pattern::Property::PropertyBigInt {
                                loc: self.spans.loc(b.span),
                                literal: literal::convert_bigint_literal(&self.spans, b),
                            }
                        }
                        other => mp::member_pattern::Property::PropertyIdentifier(
                            literal::make_identifier(
                                self.spans.loc(other.span()),
                                self.spans.slice(other.span()),
                            ),
                        ),
                    },
                    comments: None,
                }),
            },
            oxc::FlowMatchPattern::Binding(b) => mp::MatchPattern::BindingPattern {
                loc,
                inner: Arc::new(self.convert_flow_match_binding(b)),
            },
            oxc::FlowMatchPattern::Object(obj) => mp::MatchPattern::ObjectPattern {
                loc,
                inner: Arc::new(self.convert_flow_match_object(obj)),
            },
            oxc::FlowMatchPattern::Array(arr) => mp::MatchPattern::ArrayPattern {
                loc,
                inner: Arc::new(mp::ArrayPattern {
                    elements: arr
                        .elements
                        .iter()
                        .map(|el| mp::array_pattern::Element {
                            index: self.spans.loc(el.span()),
                            pattern: self.convert_flow_match_pattern(el),
                        })
                        .collect(),
                    rest: arr.rest.as_deref().map(|r| self.convert_flow_match_rest(r)),
                    comments: None,
                }),
            },
            oxc::FlowMatchPattern::Instance(inst) => {
                let constructor = match &inst.constructor {
                    oxc::Expression::Identifier(id) => {
                        mp::InstancePatternConstructor::IdentifierConstructor(
                            literal::convert_identifier_reference(&self.spans, id),
                        )
                    }
                    oxc::Expression::StaticMemberExpression(m) => {
                        mp::InstancePatternConstructor::MemberConstructor(mp::MemberPattern {
                            loc: self.spans.loc(m.span),
                            base: self.convert_member_pattern_base(&m.object),
                            property: mp::member_pattern::Property::PropertyIdentifier(
                                literal::convert_identifier_name(&self.spans, &m.property),
                            ),
                            comments: None,
                        })
                    }
                    oxc::Expression::ComputedMemberExpression(m) => {
                        mp::InstancePatternConstructor::MemberConstructor(
                            self.convert_computed_member_pattern(m),
                        )
                    }
                    other => mp::InstancePatternConstructor::IdentifierConstructor(
                        literal::make_identifier(
                            self.spans.loc(other.span()),
                            self.spans.slice(other.span()),
                        ),
                    ),
                };
                mp::MatchPattern::InstancePattern {
                    loc,
                    inner: Arc::new(mp::InstancePattern {
                        constructor,
                        properties: (
                            self.spans.loc(inst.properties.span),
                            self.convert_flow_match_object(&inst.properties),
                        ),
                        comments: None,
                    }),
                }
            }
            oxc::FlowMatchPattern::Or(or_pat) => mp::MatchPattern::OrPattern {
                loc,
                inner: Arc::new(mp::OrPattern {
                    patterns: or_pat
                        .patterns
                        .iter()
                        .map(|p| self.convert_flow_match_pattern(p))
                        .collect(),
                    comments: None,
                }),
            },
            oxc::FlowMatchPattern::As(as_pat) => {
                let target = match as_pat.kind {
                    Some(kind) => mp::as_pattern::Target::Binding {
                        loc: self.spans.loc(as_pat.id.span),
                        pattern: mp::BindingPattern {
                            kind: convert_variable_kind(kind),
                            id: literal::convert_binding_identifier(&self.spans, &as_pat.id),
                            comments: None,
                        },
                    },
                    None => mp::as_pattern::Target::Identifier(
                        literal::convert_binding_identifier(&self.spans, &as_pat.id),
                    ),
                };
                mp::MatchPattern::AsPattern {
                    loc,
                    inner: Arc::new(mp::AsPattern {
                        pattern: self.convert_flow_match_pattern(&as_pat.pattern),
                        target,
                        comments: None,
                    }),
                }
            }
        }
    }

    fn convert_computed_member_pattern(
        &self,
        m: &oxc::ComputedMemberExpression<'_>,
    ) -> mp::MemberPattern<Loc, Loc> {
        let prop = match &m.expression {
            oxc::Expression::StringLiteral(s) => mp::member_pattern::Property::PropertyString {
                loc: self.spans.loc(s.span),
                literal: literal::convert_string_literal(&self.spans, s),
            },
            oxc::Expression::NumericLiteral(n) => mp::member_pattern::Property::PropertyNumber {
                loc: self.spans.loc(n.span),
                literal: literal::convert_numeric_literal(&self.spans, n),
            },
            oxc::Expression::BigIntLiteral(b) => mp::member_pattern::Property::PropertyBigInt {
                loc: self.spans.loc(b.span),
                literal: literal::convert_bigint_literal(&self.spans, b),
            },
            other => mp::member_pattern::Property::PropertyIdentifier(literal::make_identifier(
                self.spans.loc(other.span()),
                self.spans.slice(other.span()),
            )),
        };
        mp::MemberPattern {
            loc: self.spans.loc(m.span),
            base: self.convert_member_pattern_base(&m.object),
            property: prop,
            comments: None,
        }
    }

    fn convert_member_pattern_base(
        &self,
        expr_node: &oxc::Expression<'_>,
    ) -> mp::member_pattern::Base<Loc, Loc> {
        match expr_node {
            oxc::Expression::Identifier(id) => mp::member_pattern::Base::BaseIdentifier(
                literal::convert_identifier_reference(&self.spans, id),
            ),
            oxc::Expression::StaticMemberExpression(m) => {
                mp::member_pattern::Base::BaseMember(Arc::new(mp::MemberPattern {
                    loc: self.spans.loc(m.span),
                    base: self.convert_member_pattern_base(&m.object),
                    property: mp::member_pattern::Property::PropertyIdentifier(
                        literal::convert_identifier_name(&self.spans, &m.property),
                    ),
                    comments: None,
                }))
            }
            oxc::Expression::ComputedMemberExpression(m) => mp::member_pattern::Base::BaseMember(
                Arc::new(self.convert_computed_member_pattern(m)),
            ),
            other => mp::member_pattern::Base::BaseIdentifier(literal::make_identifier(
                self.spans.loc(other.span()),
                self.spans.slice(other.span()),
            )),
        }
    }

    fn convert_flow_match_binding(
        &self,
        b: &oxc::FlowMatchBindingPattern<'_>,
    ) -> mp::BindingPattern<Loc, Loc> {
        mp::BindingPattern {
            kind: convert_variable_kind(b.kind),
            id: literal::convert_binding_identifier(&self.spans, &b.id),
            comments: None,
        }
    }

    fn convert_flow_match_rest(
        &self,
        r: &oxc::FlowMatchRestPattern<'_>,
    ) -> mp::RestPattern<Loc, Loc> {
        mp::RestPattern {
            loc: self.spans.loc(r.span),
            argument: r
                .argument
                .as_deref()
                .map(|b| (self.spans.loc(b.span), self.convert_flow_match_binding(b))),
            comments: None,
        }
    }

    fn convert_flow_match_object(
        &self,
        obj: &oxc::FlowMatchObjectPattern<'_>,
    ) -> mp::ObjectPattern<Loc, Loc> {
        let properties = obj
            .properties
            .iter()
            .map(|p| {
                let key = match &p.key {
                    oxc::PropertyKey::StaticIdentifier(id) => mp::object_pattern::Key::Identifier(
                        literal::convert_identifier_name(&self.spans, id),
                    ),
                    oxc::PropertyKey::StaticStringLiteral(s) => {
                        mp::object_pattern::Key::StringLiteral((
                            self.spans.loc(s.span),
                            literal::convert_string_literal(&self.spans, s),
                        ))
                    }
                    oxc::PropertyKey::StaticNumericLiteral(n) => {
                        mp::object_pattern::Key::NumberLiteral((
                            self.spans.loc(n.span),
                            literal::convert_numeric_literal(&self.spans, n),
                        ))
                    }
                    oxc::PropertyKey::StaticBigIntLiteral(b) => {
                        mp::object_pattern::Key::BigIntLiteral((
                            self.spans.loc(b.span),
                            literal::convert_bigint_literal(&self.spans, b),
                        ))
                    }
                    other => mp::object_pattern::Key::Identifier(literal::make_identifier(
                        self.spans.loc(other.span()),
                        self.spans.slice(other.span()),
                    )),
                };
                mp::object_pattern::Property::Valid {
                    loc: self.spans.loc(p.span),
                    property: mp::object_pattern::PropertyStruct {
                        key,
                        pattern: self.convert_flow_match_pattern(&p.pattern),
                        shorthand: p.shorthand,
                        comments: None,
                    },
                }
            })
            .collect();
        mp::ObjectPattern {
            properties,
            rest: obj.rest.as_deref().map(|r| self.convert_flow_match_rest(r)),
            comments: None,
        }
    }
}

pub fn convert_variable_kind(kind: oxc::VariableDeclarationKind) -> ast::VariableKind {
    match kind {
        oxc::VariableDeclarationKind::Var => ast::VariableKind::Var,
        oxc::VariableDeclarationKind::Let => ast::VariableKind::Let,
        oxc::VariableDeclarationKind::Const
        | oxc::VariableDeclarationKind::Using
        | oxc::VariableDeclarationKind::AwaitUsing => ast::VariableKind::Const,
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Deref;

    use flow_oxc_allocator::Allocator;
    use flow_oxc_parser::Parser;
    use flow_oxc_span::SourceType;

    use super::*;

    #[test]
    fn converts_flow_match_expression_and_all_pattern_kinds() {
        let src = r#"
const res = match (x) {
    1 | -2 => 'num',
    { kind: 'ok', const val, ...const rest } if (val > 0) => val,
    [Foo.Bar, ...const tail] as const whole => whole,
    _ => null,
};
"#;
        let allocator = Allocator::default();
        let st = SourceType::unambiguous().with_flow(true).with_jsx(true);
        let ret = Parser::new(&allocator, src, st).parse();
        assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
        let conv = Converter::new(src, None);
        let oxc::Statement::VariableDeclaration(decl) = &ret.program.body[0] else {
            panic!("expected VariableDeclaration");
        };
        let init = decl.declarations[0].init.as_ref().expect("init");
        let converted = conv.convert_expression(init);
        match converted.deref() {
            expr::ExpressionInner::Match { inner, .. } => {
                assert_eq!(inner.cases.len(), 4);
                assert!(matches!(
                    inner.cases[0].pattern,
                    mp::MatchPattern::OrPattern { .. }
                ));
                assert!(matches!(
                    inner.cases[1].pattern,
                    mp::MatchPattern::ObjectPattern { .. }
                ));
                assert!(inner.cases[1].guard.is_some());
                assert!(matches!(
                    inner.cases[2].pattern,
                    mp::MatchPattern::AsPattern { .. }
                ));
                assert!(matches!(
                    inner.cases[3].pattern,
                    mp::MatchPattern::WildcardPattern { .. }
                ));
            }
            other => panic!("expected Match, got {other:?}"),
        }
    }
}
