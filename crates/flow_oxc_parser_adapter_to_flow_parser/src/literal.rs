/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Identifier, literal, and directive conversion helpers.

use std::sync::Arc;

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_oxc_ast::ast as oxc;
use flow_oxc_str::JSStr;
use flow_parser::ast;
use flow_parser::loc::Loc;

use crate::span::SpanConverter;

/// Convert an Oxc [`JSStr`] into a [`FlowSmolStr`].
///
/// Valid UTF-8 strings are copied directly without extra allocation; lone surrogates
/// are rendered with their standard Unicode replacement / escape representation via
/// `JSStr::display`.
pub fn js_str_to_smol(s: JSStr<'_>) -> FlowSmolStr {
    match s.as_str() {
        Some(utf8) => FlowSmolStr::new(utf8),
        None => FlowSmolStr::new(s.display().to_string()),
    }
}

pub fn make_identifier(loc: Loc, name: &str) -> ast::Identifier<Loc, Loc> {
    ast::Identifier::new(ast::IdentifierInner {
        loc,
        name: FlowSmolStr::new(name),
        comments: None,
    })
}

pub fn convert_binding_identifier(
    spans: &SpanConverter<'_>,
    id: &oxc::BindingIdentifier<'_>,
) -> ast::Identifier<Loc, Loc> {
    make_identifier(spans.loc(id.span), id.name.as_str())
}

pub fn convert_identifier_reference(
    spans: &SpanConverter<'_>,
    id: &oxc::IdentifierReference<'_>,
) -> ast::Identifier<Loc, Loc> {
    make_identifier(spans.loc(id.span), id.name.as_str())
}

pub fn convert_identifier_name(
    spans: &SpanConverter<'_>,
    id: &oxc::IdentifierName<'_>,
) -> ast::Identifier<Loc, Loc> {
    make_identifier(spans.loc(id.span), id.name.as_str())
}

pub fn convert_label_identifier(
    spans: &SpanConverter<'_>,
    id: &oxc::LabelIdentifier<'_>,
) -> ast::Identifier<Loc, Loc> {
    make_identifier(spans.loc(id.span), id.name.as_str())
}

pub fn convert_private_identifier(
    spans: &SpanConverter<'_>,
    id: &oxc::PrivateIdentifier<'_>,
) -> ast::PrivateName<Loc> {
    ast::PrivateName {
        loc: spans.loc(id.span),
        name: FlowSmolStr::new(id.name.as_str()),
        comments: None,
    }
}

pub fn convert_string_literal(
    spans: &SpanConverter<'_>,
    lit: &oxc::StringLiteral<'_>,
) -> ast::StringLiteral<Loc> {
    let raw = lit
        .raw
        .map_or_else(|| spans.slice(lit.span), |r| r.as_str());
    ast::StringLiteral {
        value: js_str_to_smol(lit.value),
        raw: FlowSmolStr::new(raw),
        comments: None,
    }
}

pub fn convert_numeric_literal(
    spans: &SpanConverter<'_>,
    lit: &oxc::NumericLiteral<'_>,
) -> ast::NumberLiteral<Loc> {
    let raw = lit
        .raw
        .map_or_else(|| spans.slice(lit.span), |r| r.as_str());
    ast::NumberLiteral {
        value: lit.value,
        raw: FlowSmolStr::new(raw),
        comments: None,
    }
}

pub fn convert_bigint_literal(
    spans: &SpanConverter<'_>,
    lit: &oxc::BigIntLiteral<'_>,
) -> ast::BigIntLiteral<Loc> {
    let raw = lit
        .raw
        .map_or_else(|| spans.slice(lit.span), |r| r.as_str());
    let value = lit.value.as_str().parse::<i64>().ok();
    ast::BigIntLiteral {
        value,
        raw: FlowSmolStr::new(raw),
        comments: None,
    }
}

pub fn convert_boolean_literal(lit: &oxc::BooleanLiteral) -> ast::BooleanLiteral<Loc> {
    ast::BooleanLiteral {
        value: lit.value,
        comments: None,
    }
}

pub fn convert_regexp_literal(
    spans: &SpanConverter<'_>,
    lit: &oxc::RegExpLiteral<'_>,
) -> ast::RegExpLiteral<Loc> {
    let pattern = lit.regex.pattern.text.as_str();
    let flags = lit.regex.flags.to_string();
    let raw = lit.raw.map_or_else(
        || {
            let sliced = spans.slice(lit.span);
            if sliced.is_empty() {
                format!("/{pattern}/{flags}")
            } else {
                sliced.to_owned()
            }
        },
        |r| r.as_str().to_owned(),
    );
    ast::RegExpLiteral {
        pattern: FlowSmolStr::new(pattern),
        flags,
        raw,
        comments: None,
    }
}

pub fn convert_directive(
    spans: &SpanConverter<'_>,
    dir: &oxc::Directive<'_>,
    module_ref_prefix: Option<&str>,
) -> ast::statement::Statement<Loc, Loc> {
    let loc = spans.loc(dir.span);
    let expr_loc = spans.loc(dir.expression.span);
    let lit = convert_string_literal(spans, &dir.expression);
    let (expression, directive) = if let Some(prefix) = module_ref_prefix
        && lit.value.starts_with(prefix)
    {
        (
            ast::expression::Expression::new(ast::expression::ExpressionInner::ModuleRefLiteral {
                loc: expr_loc.dupe(),
                inner: Arc::new(ast::ModuleRefLiteral {
                    value: lit.value,
                    require_loc: expr_loc,
                    def_loc_opt: None,
                    prefix_len: prefix.len(),
                    raw: lit.raw,
                    comments: None,
                }),
            }),
            None,
        )
    } else {
        (
            ast::expression::Expression::new(ast::expression::ExpressionInner::StringLiteral {
                loc: expr_loc,
                inner: Arc::new(lit),
            }),
            Some(dir.directive.as_str().to_owned()),
        )
    };
    ast::statement::Statement::new(ast::statement::StatementInner::Expression {
        loc,
        inner: Arc::new(ast::statement::Expression {
            expression,
            directive,
            comments: None,
        }),
    })
}

pub fn convert_hashbang(spans: &SpanConverter<'_>, hashbang: &oxc::Hashbang<'_>) -> (Loc, String) {
    (spans.loc(hashbang.span), hashbang.value.as_str().to_owned())
}

pub fn make_null_literal_expr(loc: Loc) -> ast::expression::Expression<Loc, Loc> {
    ast::expression::Expression::new(ast::expression::ExpressionInner::NullLiteral {
        loc,
        inner: Arc::new(None),
    })
}
