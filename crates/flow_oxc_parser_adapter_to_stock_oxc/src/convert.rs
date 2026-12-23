/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Primitive and leaf-node conversions between `flow_oxc_*` and stock `oxc_*` (`0.164.0`).

use std::collections::HashMap;

use flow_oxc_ast::AstKind as FlowAstKind;
use flow_oxc_ast::ast as flow_ast;
use flow_oxc_ast_visit::Visit as FlowVisit;
use flow_oxc_span::GetSpan as FlowGetSpan;
use flow_oxc_span::Span as FlowSpan;
use flow_oxc_str::Ident as FlowIdent;
use flow_oxc_str::JSStr as FlowJSStr;
use flow_oxc_str::Str as FlowStr;
use flow_oxc_syntax::node::NodeId as FlowNodeId;
use flow_oxc_syntax::operator as flow_op;
use oxc_allocator::GetAllocator;
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::AstKind;
use oxc_ast::ast as oxc;
use oxc_ast::builder::GetAstBuilder;
use oxc_ast_visit::Visit;
use oxc_span::GetSpan;
use oxc_span::SourceType;
use oxc_span::Span;
use oxc_str::Ident;
use oxc_str::JSStr;
use oxc_str::JSStrBuilder;
use oxc_str::Str;
use oxc_syntax::node::NodeId;
use oxc_syntax::operator as oxc_op;

#[inline]
pub fn convert_span(span: FlowSpan) -> Span {
    Span::new(span.start, span.end)
}

#[inline]
pub fn convert_str<'b>(s: FlowStr<'_>, alloc: &impl GetAllocator<'b>) -> Str<'b> {
    Str::from_str_in(s.as_str(), alloc)
}

#[inline]
pub fn convert_ident<'b>(s: FlowIdent<'_>, alloc: &impl GetAllocator<'b>) -> Ident<'b> {
    Ident::from_str_in(s.as_str(), alloc)
}

pub fn convert_js_str<'b>(s: FlowJSStr<'_>, alloc: &impl GetAllocator<'b>) -> JSStr<'b> {
    if let Some(utf8) = s.as_str() {
        return JSStr::from_str_in(utf8, alloc);
    }
    let mut builder = JSStrBuilder::new_in(alloc);
    for unit in s.encode_utf16() {
        builder.push_code_unit(unit);
    }
    builder.into_js_str()
}

pub fn convert_source_type(st: flow_oxc_span::SourceType) -> SourceType {
    let base = if st.is_module() {
        SourceType::mjs()
    } else if st.is_commonjs() {
        SourceType::cjs()
    } else if st.is_unambiguous() {
        SourceType::unambiguous()
    } else {
        SourceType::default()
    };
    base.with_jsx(st.is_jsx())
}

pub fn convert_comment(c: &flow_ast::Comment) -> Option<oxc::Comment> {
    let kind = match c.kind {
        flow_ast::CommentKind::Line => oxc::CommentKind::Line,
        flow_ast::CommentKind::SingleLineBlock => oxc::CommentKind::SingleLineBlock,
        flow_ast::CommentKind::MultiLineBlock => oxc::CommentKind::MultiLineBlock,
        flow_ast::CommentKind::HtmlOpen => oxc::CommentKind::HtmlOpen,
        flow_ast::CommentKind::HtmlClose => oxc::CommentKind::HtmlClose,
        // Flow escaped comments (`/* ... *-/`) reference verbatim `*-/` spans in `source_text`,
        // which would emit an unterminated block comment in stock `oxc_codegen`.
        flow_ast::CommentKind::FlowEscapedSingleLineBlock
        | flow_ast::CommentKind::FlowEscapedMultiLineBlock => return None,
    };
    let mut out = oxc::Comment::new(c.span.start, c.span.end, kind);
    out.attached_to = c.attached_to;
    out.position = match c.position {
        flow_ast::CommentPosition::Leading => oxc::CommentPosition::Leading,
        flow_ast::CommentPosition::Trailing => oxc::CommentPosition::Trailing,
    };
    out.placement = match c.placement {
        flow_ast::CommentPlacement::Leading => oxc::CommentPlacement::Leading,
        flow_ast::CommentPlacement::Trailing => oxc::CommentPlacement::Trailing,
        flow_ast::CommentPlacement::Dangling => oxc::CommentPlacement::Dangling,
    };
    out.content = match c.content {
        flow_ast::CommentContent::None => oxc::CommentContent::None,
        flow_ast::CommentContent::Legal => oxc::CommentContent::Legal,
        flow_ast::CommentContent::Jsdoc => oxc::CommentContent::Jsdoc,
        flow_ast::CommentContent::JsdocLegal => oxc::CommentContent::JsdocLegal,
        flow_ast::CommentContent::Pure => oxc::CommentContent::Pure,
        flow_ast::CommentContent::PureNotApplied => oxc::CommentContent::PureNotApplied,
        flow_ast::CommentContent::NoSideEffects => oxc::CommentContent::NoSideEffects,
        flow_ast::CommentContent::NoSideEffectsNotApplied => {
            oxc::CommentContent::NoSideEffectsNotApplied
        }
        flow_ast::CommentContent::Webpack => oxc::CommentContent::Webpack,
        flow_ast::CommentContent::Vite => oxc::CommentContent::Vite,
        flow_ast::CommentContent::CoverageIgnore => oxc::CommentContent::CoverageIgnore,
        flow_ast::CommentContent::Turbopack => oxc::CommentContent::Turbopack,
        flow_ast::CommentContent::CoverageIgnoreFile => oxc::CommentContent::CoverageIgnoreFile,
        flow_ast::CommentContent::PropertyKey => oxc::CommentContent::PropertyKey,
        flow_ast::CommentContent::NoInline => oxc::CommentContent::NoInline,
    };
    out.newlines = oxc::CommentNewlines::from_bits_truncate(c.newlines.bits());
    Some(out)
}

/// Remap `flow_oxc_ast` comment owner [`FlowNodeId`]s to the corresponding stock [`NodeId`]s
/// on the lowered [`oxc::Program`] so stock `oxc_codegen` 0.164+ retains comments.
pub fn remap_comment_node_ids(
    flow_program: &flow_ast::Program<'_>,
    flow_owners: &[Option<FlowNodeId>],
    lowered: &oxc::Program<'_>,
) {
    if lowered.comments.is_empty() {
        return;
    }

    let mut flow_spans: HashMap<FlowNodeId, Option<FlowSpan>> = HashMap::new();
    for &owner in flow_owners {
        if let Some(id) = owner
            && id != FlowNodeId::ROOT
        {
            flow_spans.insert(id, None);
        }
    }

    struct FlowSpanCollector<'m> {
        spans: &'m mut HashMap<FlowNodeId, Option<FlowSpan>>,
    }

    impl<'a> FlowVisit<'a> for FlowSpanCollector<'_> {
        fn enter_node(&mut self, kind: FlowAstKind<'a>) {
            if let Some(slot) = self.spans.get_mut(&kind.node_id()) {
                *slot = Some(kind.span());
            }
        }
    }

    struct StockNodeIndex {
        exact_by_span: HashMap<Span, NodeId>,
        call_by_span: HashMap<Span, NodeId>,
        fn_by_span: HashMap<Span, NodeId>,
        by_start: HashMap<u32, NodeId>,
        by_end: HashMap<u32, NodeId>,
    }

    impl<'a> Visit<'a> for StockNodeIndex {
        fn enter_node(&mut self, kind: AstKind<'a>) {
            if matches!(kind, AstKind::Program(_)) {
                return;
            }
            let span = kind.span();
            if span.is_empty() {
                return;
            }
            let id = kind.node_id();
            self.exact_by_span.entry(span).or_insert(id);
            self.by_start.entry(span.start).or_insert(id);
            self.by_end.entry(span.end).or_insert(id);
            match kind {
                AstKind::CallExpression(_) | AstKind::NewExpression(_) => {
                    self.call_by_span.entry(span).or_insert(id);
                }
                AstKind::Function(_) | AstKind::ArrowFunctionExpression(_) => {
                    self.fn_by_span.entry(span).or_insert(id);
                }
                _ => {}
            }
        }
    }

    let mut stock_index = StockNodeIndex {
        exact_by_span: HashMap::new(),
        call_by_span: HashMap::new(),
        fn_by_span: HashMap::new(),
        by_start: HashMap::new(),
        by_end: HashMap::new(),
    };
    if !flow_spans.is_empty() {
        let mut collector = FlowSpanCollector {
            spans: &mut flow_spans,
        };
        collector.visit_program(flow_program);
        stock_index.visit_program(lowered);
    }

    for (&flow_owner, lowered_comment) in flow_owners.iter().zip(&lowered.comments) {
        let mapped = match flow_owner {
            None => None,
            Some(id) if id == FlowNodeId::ROOT => Some(NodeId::ROOT),
            Some(id) => flow_spans
                .get(&id)
                .and_then(|opt| *opt)
                .and_then(|flow_span| {
                    let span = convert_span(flow_span);
                    match lowered_comment.content {
                        oxc::CommentContent::Pure => stock_index.call_by_span.get(&span).copied(),
                        oxc::CommentContent::NoSideEffects => {
                            stock_index.fn_by_span.get(&span).copied()
                        }
                        _ => stock_index.exact_by_span.get(&span).copied().or_else(|| {
                            match lowered_comment.placement {
                                oxc::CommentPlacement::Trailing => stock_index
                                    .by_end
                                    .get(&lowered_comment.attached_to)
                                    .or_else(|| stock_index.by_end.get(&span.end))
                                    .copied(),
                                oxc::CommentPlacement::Leading
                                | oxc::CommentPlacement::Dangling => stock_index
                                    .by_start
                                    .get(&lowered_comment.attached_to)
                                    .or_else(|| stock_index.by_start.get(&span.start))
                                    .copied(),
                            }
                        }),
                    }
                }),
        };
        lowered_comment.node_id.set(mapped);
    }
}

pub fn convert_hashbang<'b>(
    h: &flow_ast::Hashbang<'_>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::Hashbang<'b> {
    let alloc = b.builder().allocator();
    oxc::Hashbang::new(convert_span(h.span), convert_str(h.value, &alloc), b)
}

pub fn convert_directive<'b>(
    d: &flow_ast::Directive<'_>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::Directive<'b> {
    let alloc = b.builder().allocator();
    oxc::Directive::new(
        convert_span(d.span),
        convert_string_literal(&d.expression, b),
        convert_str(d.directive, &alloc),
        b,
    )
}

pub fn convert_identifier_name<'b>(
    id: &flow_ast::IdentifierName<'_>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::IdentifierName<'b> {
    let alloc = b.builder().allocator();
    oxc::IdentifierName::new(convert_span(id.span), convert_ident(id.name, &alloc), b)
}

pub fn convert_identifier_reference<'b>(
    id: &flow_ast::IdentifierReference<'_>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::IdentifierReference<'b> {
    let alloc = b.builder().allocator();
    oxc::IdentifierReference::new(convert_span(id.span), convert_ident(id.name, &alloc), b)
}

pub fn convert_binding_identifier<'b>(
    id: &flow_ast::BindingIdentifier<'_>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::BindingIdentifier<'b> {
    let alloc = b.builder().allocator();
    oxc::BindingIdentifier::new(convert_span(id.span), convert_ident(id.name, &alloc), b)
}

pub fn convert_label_identifier<'b>(
    id: &flow_ast::LabelIdentifier<'_>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::LabelIdentifier<'b> {
    let alloc = b.builder().allocator();
    oxc::LabelIdentifier::new(convert_span(id.span), convert_ident(id.name, &alloc), b)
}

pub fn convert_private_identifier<'b>(
    id: &flow_ast::PrivateIdentifier<'_>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::PrivateIdentifier<'b> {
    let alloc = b.builder().allocator();
    oxc::PrivateIdentifier::new(convert_span(id.span), convert_ident(id.name, &alloc), b)
}

pub fn make_identifier_name<'b>(
    span: Span,
    name: &str,
    b: &impl GetAstBuilder<'b>,
) -> oxc::IdentifierName<'b> {
    let alloc = b.builder().allocator();
    oxc::IdentifierName::new(span, Ident::from_str_in(name, &alloc), b)
}

pub fn make_identifier_reference<'b>(
    span: Span,
    name: &str,
    b: &impl GetAstBuilder<'b>,
) -> oxc::IdentifierReference<'b> {
    let alloc = b.builder().allocator();
    oxc::IdentifierReference::new(span, Ident::from_str_in(name, &alloc), b)
}

pub fn make_identifier_expr<'b>(
    span: Span,
    name: &str,
    b: &impl GetAstBuilder<'b>,
) -> oxc::Expression<'b> {
    let alloc = b.builder().allocator();
    oxc::Expression::Identifier(oxc::IdentifierReference::boxed(
        span,
        Ident::from_str_in(name, &alloc),
        b,
    ))
}

pub fn make_binding_identifier<'b>(
    span: Span,
    name: &str,
    b: &impl GetAstBuilder<'b>,
) -> oxc::BindingIdentifier<'b> {
    let alloc = b.builder().allocator();
    oxc::BindingIdentifier::new(span, Ident::from_str_in(name, &alloc), b)
}

pub fn make_binding_pattern_ident<'b>(
    span: Span,
    name: &str,
    b: &impl GetAstBuilder<'b>,
) -> oxc::BindingPattern<'b> {
    let alloc = b.builder().allocator();
    oxc::BindingPattern::BindingIdentifier(oxc::BindingIdentifier::boxed(
        span,
        Ident::from_str_in(name, &alloc),
        b,
    ))
}

/// Build a synthetic `StringLiteral`. Uses `Span::default()` (`0..0`) so stock
/// `oxc_semantic::check_string_literal` never scans unrelated source text for
/// legacy octal escapes.
pub fn make_string_literal<'b>(
    _span: Span,
    value: &str,
    b: &impl GetAstBuilder<'b>,
) -> oxc::StringLiteral<'b> {
    let alloc = b.builder().allocator();
    oxc::StringLiteral::new(Span::default(), JSStr::from_str_in(value, &alloc), None, b)
}

pub fn make_string_literal_expr<'b>(
    _span: Span,
    value: &str,
    b: &impl GetAstBuilder<'b>,
) -> oxc::Expression<'b> {
    let alloc = b.builder().allocator();
    oxc::Expression::StringLiteral(oxc::StringLiteral::boxed(
        Span::default(),
        JSStr::from_str_in(value, &alloc),
        None,
        b,
    ))
}

pub fn make_js_string_literal<'b>(
    value: JSStr<'b>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::StringLiteral<'b> {
    oxc::StringLiteral::new(Span::default(), value, None, b)
}

pub fn make_js_string_literal_expr<'b>(
    value: JSStr<'b>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::Expression<'b> {
    oxc::Expression::StringLiteral(oxc::StringLiteral::boxed(Span::default(), value, None, b))
}

pub fn make_static_member_expr<'b>(
    span: Span,
    object: oxc::Expression<'b>,
    property: &str,
    b: &impl GetAstBuilder<'b>,
) -> oxc::Expression<'b> {
    oxc::Expression::StaticMemberExpression(oxc::StaticMemberExpression::boxed(
        span,
        object,
        make_identifier_name(span, property, b),
        false,
        b,
    ))
}

pub fn make_call_expr<'b>(
    span: Span,
    callee: oxc::Expression<'b>,
    arguments: ArenaVec<'b, oxc::Argument<'b>>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::Expression<'b> {
    oxc::Expression::CallExpression(oxc::CallExpression::boxed(
        span, callee, None, arguments, false, b,
    ))
}

pub fn convert_boolean_literal<'b>(
    lit: &flow_ast::BooleanLiteral,
    b: &impl GetAstBuilder<'b>,
) -> oxc::BooleanLiteral {
    oxc::BooleanLiteral::new(convert_span(lit.span), lit.value, b)
}

pub fn convert_null_literal<'b>(
    lit: &flow_ast::NullLiteral,
    b: &impl GetAstBuilder<'b>,
) -> oxc::NullLiteral {
    oxc::NullLiteral::new(convert_span(lit.span), b)
}

pub fn convert_numeric_literal<'b>(
    n: &flow_ast::NumericLiteral<'_>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::NumericLiteral<'b> {
    let alloc = b.builder().allocator();
    oxc::NumericLiteral::new(
        convert_span(n.span),
        n.value,
        n.raw.map(|r| convert_str(r, &alloc)),
        b,
    )
}

pub fn convert_bigint_literal<'b>(
    lit: &flow_ast::BigIntLiteral<'_>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::BigIntLiteral<'b> {
    let alloc = b.builder().allocator();
    oxc::BigIntLiteral::new(
        convert_span(lit.span),
        convert_str(lit.value, &alloc),
        lit.raw.map(|r| convert_str(r, &alloc)),
        b,
    )
}

pub fn convert_string_literal<'b>(
    s: &flow_ast::StringLiteral<'_>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::StringLiteral<'b> {
    let alloc = b.builder().allocator();
    oxc::StringLiteral::new(
        convert_span(s.span),
        convert_js_str(s.value, &alloc),
        s.raw.map(|r| convert_str(r, &alloc)),
        b,
    )
}

pub fn convert_regexp_literal<'b>(
    r: &flow_ast::RegExpLiteral<'_>,
    b: &impl GetAstBuilder<'b>,
) -> oxc::RegExpLiteral<'b> {
    let alloc = b.builder().allocator();
    let regex = oxc::RegExp {
        pattern: oxc::RegExpPattern {
            text: convert_str(r.regex.pattern.text, &alloc),
            pattern: None,
        },
        flags: oxc::RegExpFlags::from_bits_truncate(r.regex.flags.bits()),
    };
    oxc::RegExpLiteral::new(
        convert_span(r.span),
        regex,
        r.raw.map(|raw| convert_str(raw, &alloc)),
        b,
    )
}

pub fn convert_unary_op(op: flow_op::UnaryOperator) -> oxc_op::UnaryOperator {
    match op {
        flow_op::UnaryOperator::UnaryNegation => oxc_op::UnaryOperator::UnaryNegation,
        flow_op::UnaryOperator::UnaryPlus => oxc_op::UnaryOperator::UnaryPlus,
        flow_op::UnaryOperator::LogicalNot => oxc_op::UnaryOperator::LogicalNot,
        flow_op::UnaryOperator::BitwiseNot => oxc_op::UnaryOperator::BitwiseNot,
        flow_op::UnaryOperator::Typeof => oxc_op::UnaryOperator::Typeof,
        flow_op::UnaryOperator::Void => oxc_op::UnaryOperator::Void,
        flow_op::UnaryOperator::Delete => oxc_op::UnaryOperator::Delete,
    }
}

pub fn convert_update_op(op: flow_op::UpdateOperator) -> oxc_op::UpdateOperator {
    match op {
        flow_op::UpdateOperator::Increment => oxc_op::UpdateOperator::Increment,
        flow_op::UpdateOperator::Decrement => oxc_op::UpdateOperator::Decrement,
    }
}

pub fn convert_binary_op(op: flow_op::BinaryOperator) -> oxc_op::BinaryOperator {
    match op {
        flow_op::BinaryOperator::Equality => oxc_op::BinaryOperator::Equality,
        flow_op::BinaryOperator::Inequality => oxc_op::BinaryOperator::Inequality,
        flow_op::BinaryOperator::StrictEquality => oxc_op::BinaryOperator::StrictEquality,
        flow_op::BinaryOperator::StrictInequality => oxc_op::BinaryOperator::StrictInequality,
        flow_op::BinaryOperator::LessThan => oxc_op::BinaryOperator::LessThan,
        flow_op::BinaryOperator::LessEqualThan => oxc_op::BinaryOperator::LessEqualThan,
        flow_op::BinaryOperator::GreaterThan => oxc_op::BinaryOperator::GreaterThan,
        flow_op::BinaryOperator::GreaterEqualThan => oxc_op::BinaryOperator::GreaterEqualThan,
        flow_op::BinaryOperator::ShiftLeft => oxc_op::BinaryOperator::ShiftLeft,
        flow_op::BinaryOperator::ShiftRight => oxc_op::BinaryOperator::ShiftRight,
        flow_op::BinaryOperator::ShiftRightZeroFill => oxc_op::BinaryOperator::ShiftRightZeroFill,
        flow_op::BinaryOperator::Addition => oxc_op::BinaryOperator::Addition,
        flow_op::BinaryOperator::Subtraction => oxc_op::BinaryOperator::Subtraction,
        flow_op::BinaryOperator::Multiplication => oxc_op::BinaryOperator::Multiplication,
        flow_op::BinaryOperator::Division => oxc_op::BinaryOperator::Division,
        flow_op::BinaryOperator::Remainder => oxc_op::BinaryOperator::Remainder,
        flow_op::BinaryOperator::BitwiseOR => oxc_op::BinaryOperator::BitwiseOR,
        flow_op::BinaryOperator::BitwiseXOR => oxc_op::BinaryOperator::BitwiseXOR,
        flow_op::BinaryOperator::BitwiseAnd => oxc_op::BinaryOperator::BitwiseAnd,
        flow_op::BinaryOperator::In => oxc_op::BinaryOperator::In,
        flow_op::BinaryOperator::Instanceof => oxc_op::BinaryOperator::Instanceof,
        flow_op::BinaryOperator::Exponential => oxc_op::BinaryOperator::Exponential,
    }
}

pub fn convert_logical_op(op: flow_op::LogicalOperator) -> oxc_op::LogicalOperator {
    match op {
        flow_op::LogicalOperator::Or => oxc_op::LogicalOperator::Or,
        flow_op::LogicalOperator::And => oxc_op::LogicalOperator::And,
        flow_op::LogicalOperator::Coalesce => oxc_op::LogicalOperator::Coalesce,
    }
}

pub fn convert_assignment_op(op: flow_op::AssignmentOperator) -> oxc_op::AssignmentOperator {
    match op {
        flow_op::AssignmentOperator::Assign => oxc_op::AssignmentOperator::Assign,
        flow_op::AssignmentOperator::Addition => oxc_op::AssignmentOperator::Addition,
        flow_op::AssignmentOperator::Subtraction => oxc_op::AssignmentOperator::Subtraction,
        flow_op::AssignmentOperator::Multiplication => oxc_op::AssignmentOperator::Multiplication,
        flow_op::AssignmentOperator::Division => oxc_op::AssignmentOperator::Division,
        flow_op::AssignmentOperator::Remainder => oxc_op::AssignmentOperator::Remainder,
        flow_op::AssignmentOperator::ShiftLeft => oxc_op::AssignmentOperator::ShiftLeft,
        flow_op::AssignmentOperator::ShiftRight => oxc_op::AssignmentOperator::ShiftRight,
        flow_op::AssignmentOperator::ShiftRightZeroFill => {
            oxc_op::AssignmentOperator::ShiftRightZeroFill
        }
        flow_op::AssignmentOperator::BitwiseOR => oxc_op::AssignmentOperator::BitwiseOR,
        flow_op::AssignmentOperator::BitwiseXOR => oxc_op::AssignmentOperator::BitwiseXOR,
        flow_op::AssignmentOperator::BitwiseAnd => oxc_op::AssignmentOperator::BitwiseAnd,
        flow_op::AssignmentOperator::LogicalAnd => oxc_op::AssignmentOperator::LogicalAnd,
        flow_op::AssignmentOperator::LogicalOr => oxc_op::AssignmentOperator::LogicalOr,
        flow_op::AssignmentOperator::LogicalNullish => oxc_op::AssignmentOperator::LogicalNullish,
        flow_op::AssignmentOperator::Exponential => oxc_op::AssignmentOperator::Exponential,
    }
}

pub fn convert_variable_kind(
    kind: flow_ast::VariableDeclarationKind,
) -> oxc::VariableDeclarationKind {
    match kind {
        flow_ast::VariableDeclarationKind::Var => oxc::VariableDeclarationKind::Var,
        flow_ast::VariableDeclarationKind::Const => oxc::VariableDeclarationKind::Const,
        flow_ast::VariableDeclarationKind::Let => oxc::VariableDeclarationKind::Let,
        flow_ast::VariableDeclarationKind::Using => oxc::VariableDeclarationKind::Using,
        flow_ast::VariableDeclarationKind::AwaitUsing => oxc::VariableDeclarationKind::AwaitUsing,
    }
}

pub fn convert_import_phase(phase: flow_ast::ImportPhase) -> oxc::ImportPhase {
    match phase {
        flow_ast::ImportPhase::Source => oxc::ImportPhase::Source,
        flow_ast::ImportPhase::Defer => oxc::ImportPhase::Defer,
    }
}
