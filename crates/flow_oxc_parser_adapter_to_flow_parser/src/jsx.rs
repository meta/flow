/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Conversion of JSX AST nodes from `flow_oxc_ast` into `flow_parser::ast::jsx`.

use std::sync::Arc;

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_oxc_ast::ast as oxc;
use flow_oxc_span::GetSpan;
use flow_parser::ast::expression as expr;
use flow_parser::ast::jsx;
use flow_parser::loc::Loc;

use crate::Converter;
use crate::literal;

impl<'a> Converter<'a> {
    pub fn convert_jsx_element_expr(&self, el: &oxc::JSXElement<'_>) -> expr::Expression<Loc, Loc> {
        expr::Expression::new(expr::ExpressionInner::JSXElement {
            loc: self.spans.loc(el.span),
            inner: Arc::new(self.convert_jsx_element(el)),
        })
    }

    pub fn convert_jsx_fragment_expr(
        &self,
        frag: &oxc::JSXFragment<'_>,
    ) -> expr::Expression<Loc, Loc> {
        expr::Expression::new(expr::ExpressionInner::JSXFragment {
            loc: self.spans.loc(frag.span),
            inner: Arc::new(self.convert_jsx_fragment(frag)),
        })
    }

    pub fn convert_jsx_element(&self, el: &oxc::JSXElement<'_>) -> jsx::Element<Loc, Loc> {
        let loc = self.spans.loc(el.span);
        let after_last = el
            .opening_element
            .attributes
            .last()
            .map(|a| a.span().end)
            .or_else(|| {
                el.opening_element
                    .type_arguments
                    .as_deref()
                    .map(|t| t.span.end)
            })
            .unwrap_or(el.opening_element.name.span().end);
        let source = self.spans.source_text();
        let tail_start = crate::span::skip_ws_and_comments(source, after_last) as usize;
        let tail_end = (el.opening_element.span.end as usize).min(source.len());
        let self_closing = el.closing_element.is_none()
            && tail_start < tail_end
            && source[tail_start..tail_end].trim_start().starts_with('/');
        let opening_element = jsx::Opening {
            loc: self.spans.loc(el.opening_element.span),
            name: self.convert_jsx_element_name(&el.opening_element.name),
            targs: el
                .opening_element
                .type_arguments
                .as_deref()
                .map(|a| self.convert_call_type_args(a)),
            self_closing,
            attributes: el
                .opening_element
                .attributes
                .iter()
                .map(|attr| self.convert_jsx_attribute_item(attr))
                .collect(),
            props: loc.dupe(),
        };
        let closing_element = el.closing_element.as_deref().map(|c| jsx::Closing {
            loc: self.spans.loc(c.span),
            name: self.convert_jsx_element_name(&c.name),
        });
        let children = self.convert_jsx_children(&el.children);
        let children_end = match el.closing_element.as_deref() {
            Some(c) => c.span.start,
            None if !self_closing && !el.children.is_empty() => el.span.end,
            None => el.opening_element.span.end,
        };
        let children_loc = self.children_span_loc(el.opening_element.span.end, children_end);
        jsx::Element {
            opening_element,
            closing_element,
            children: (children_loc, children),
            comments: None,
        }
    }

    pub fn convert_jsx_fragment(&self, frag: &oxc::JSXFragment<'_>) -> jsx::Fragment<Loc, Loc> {
        let open_loc = self.spans.loc(frag.opening_fragment.span);
        let close_loc = self.spans.loc(frag.closing_fragment.span);
        let children = self.convert_jsx_children(&frag.children);
        let children_loc = self.children_span_loc(
            frag.opening_fragment.span.end,
            frag.closing_fragment.span.start,
        );
        jsx::Fragment {
            frag_opening_element: open_loc,
            frag_closing_element: close_loc,
            frag_children: (children_loc, children),
            frag_comments: None,
        }
    }

    fn children_span_loc(&self, start: u32, end: u32) -> Loc {
        self.spans
            .loc(flow_oxc_span::Span::new(start, end.max(start)))
    }

    fn convert_jsx_ident(&self, id: &oxc::JSXIdentifier<'_>) -> jsx::Identifier<Loc, Loc> {
        jsx::Identifier {
            loc: self.spans.loc(id.span),
            name: FlowSmolStr::new(id.name.as_str()),
            comments: None,
        }
    }

    fn convert_jsx_namespaced_name(
        &self,
        ns: &oxc::JSXNamespacedName<'_>,
    ) -> jsx::NamespacedName<Loc, Loc> {
        jsx::NamespacedName {
            loc: self.spans.loc(ns.span),
            namespace: self.convert_jsx_ident(&ns.namespace),
            name: self.convert_jsx_ident(&ns.name),
        }
    }

    fn convert_jsx_member_expression(
        &self,
        mem: &oxc::JSXMemberExpression<'_>,
    ) -> jsx::MemberExpression<Loc, Loc> {
        let object = match &mem.object {
            oxc::JSXMemberExpressionObject::IdentifierReference(id) => {
                jsx::member_expression::Object::Identifier(jsx::Identifier {
                    loc: self.spans.loc(id.span),
                    name: FlowSmolStr::new(id.name.as_str()),
                    comments: None,
                })
            }
            oxc::JSXMemberExpressionObject::MemberExpression(inner) => {
                jsx::member_expression::Object::MemberExpression(Arc::new(
                    self.convert_jsx_member_expression(inner),
                ))
            }
            oxc::JSXMemberExpressionObject::ThisExpression(this_expr) => {
                jsx::member_expression::Object::Identifier(jsx::Identifier {
                    loc: self.spans.loc(this_expr.span),
                    name: FlowSmolStr::new("this"),
                    comments: None,
                })
            }
        };
        jsx::MemberExpression {
            loc: self.spans.loc(mem.span),
            object,
            property: self.convert_jsx_ident(&mem.property),
        }
    }

    fn convert_jsx_element_name(&self, name: &oxc::JSXElementName<'_>) -> jsx::Name<Loc, Loc> {
        match name {
            oxc::JSXElementName::Identifier(id) => {
                jsx::Name::Identifier(self.convert_jsx_ident(id))
            }
            oxc::JSXElementName::IdentifierReference(id) => {
                jsx::Name::Identifier(jsx::Identifier {
                    loc: self.spans.loc(id.span),
                    name: FlowSmolStr::new(id.name.as_str()),
                    comments: None,
                })
            }
            oxc::JSXElementName::ThisExpression(this_expr) => {
                jsx::Name::Identifier(jsx::Identifier {
                    loc: self.spans.loc(this_expr.span),
                    name: FlowSmolStr::new("this"),
                    comments: None,
                })
            }
            oxc::JSXElementName::NamespacedName(ns) => {
                jsx::Name::NamespacedName(self.convert_jsx_namespaced_name(ns))
            }
            oxc::JSXElementName::MemberExpression(mem) => {
                jsx::Name::MemberExpression(self.convert_jsx_member_expression(mem))
            }
        }
    }

    fn convert_jsx_attribute_item(
        &self,
        item: &oxc::JSXAttributeItem<'_>,
    ) -> jsx::OpeningAttribute<Loc, Loc> {
        match item {
            oxc::JSXAttributeItem::Attribute(attr) => {
                let name = match &attr.name {
                    oxc::JSXAttributeName::Identifier(id) => {
                        jsx::attribute::Name::Identifier(self.convert_jsx_ident(id))
                    }
                    oxc::JSXAttributeName::NamespacedName(ns) => {
                        jsx::attribute::Name::NamespacedName(self.convert_jsx_namespaced_name(ns))
                    }
                };
                let value = attr.value.as_ref().map(|v| match v {
                    oxc::JSXAttributeValue::StringLiteral(s) => {
                        let mut lit = literal::convert_string_literal(&self.spans, s);
                        lit.value = FlowSmolStr::new(decode_jsx_entities(lit.value.as_str()));
                        jsx::attribute::Value::StringLiteral((self.spans.loc(s.span), lit))
                    }
                    oxc::JSXAttributeValue::ExpressionContainer(ec) => {
                        jsx::attribute::Value::ExpressionContainer((
                            self.spans.loc(ec.span),
                            self.convert_jsx_expression_container(ec),
                        ))
                    }
                    oxc::JSXAttributeValue::Element(el) => {
                        jsx::attribute::Value::ExpressionContainer((
                            self.spans.loc(el.span),
                            jsx::ExpressionContainer {
                                expression: jsx::expression_container::Expression::Expression(
                                    self.convert_jsx_element_expr(el),
                                ),
                                comments: None,
                            },
                        ))
                    }
                    oxc::JSXAttributeValue::Fragment(frag) => {
                        jsx::attribute::Value::ExpressionContainer((
                            self.spans.loc(frag.span),
                            jsx::ExpressionContainer {
                                expression: jsx::expression_container::Expression::Expression(
                                    self.convert_jsx_fragment_expr(frag),
                                ),
                                comments: None,
                            },
                        ))
                    }
                });
                jsx::OpeningAttribute::Attribute(jsx::Attribute {
                    loc: self.spans.loc(attr.span),
                    name,
                    value,
                })
            }
            oxc::JSXAttributeItem::SpreadAttribute(spread) => {
                jsx::OpeningAttribute::SpreadAttribute(jsx::SpreadAttribute {
                    loc: self.spans.loc(spread.span),
                    argument: self.convert_expression(&spread.argument),
                    comments: None,
                })
            }
        }
    }

    fn convert_jsx_expression_container(
        &self,
        ec: &oxc::JSXExpressionContainer<'_>,
    ) -> jsx::ExpressionContainer<Loc, Loc> {
        let expression = match &ec.expression {
            oxc::JSXExpression::EmptyExpression(_) => {
                jsx::expression_container::Expression::EmptyExpression
            }
            other => match other.as_expression() {
                Some(e) => {
                    jsx::expression_container::Expression::Expression(self.convert_expression(e))
                }
                None => jsx::expression_container::Expression::EmptyExpression,
            },
        };
        jsx::ExpressionContainer {
            expression,
            comments: None,
        }
    }

    fn convert_jsx_children(&self, children: &[oxc::JSXChild<'_>]) -> Vec<jsx::Child<Loc, Loc>> {
        children
            .iter()
            .map(|child| {
                let loc = self.spans.loc(child.span());
                match child {
                    oxc::JSXChild::Text(t) => jsx::Child::Text {
                        loc,
                        inner: jsx::Text {
                            value: FlowSmolStr::new(decode_jsx_entities(t.value.as_str())),
                            raw: FlowSmolStr::new(
                                t.raw
                                    .map_or_else(|| self.spans.slice(t.span), |r| r.as_str()),
                            ),
                        },
                    },
                    oxc::JSXChild::Element(el) => jsx::Child::Element {
                        loc,
                        inner: self.convert_jsx_element(el),
                    },
                    oxc::JSXChild::Fragment(frag) => jsx::Child::Fragment {
                        loc,
                        inner: self.convert_jsx_fragment(frag),
                    },
                    oxc::JSXChild::ExpressionContainer(ec) => jsx::Child::ExpressionContainer {
                        loc,
                        inner: self.convert_jsx_expression_container(ec),
                    },
                    oxc::JSXChild::Spread(spread) => jsx::Child::SpreadChild {
                        loc,
                        inner: jsx::SpreadChild {
                            expression: self.convert_expression(&spread.expression),
                            comments: None,
                        },
                    },
                }
            })
            .collect()
    }
}

fn decode_jsx_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after_amp = &rest[amp + 1..];
        if let Some(semi) = after_amp.find(';') {
            let entity = &after_amp[..semi];
            if let Some(ch) = decode_html_entity(entity) {
                out.push(ch);
                rest = &after_amp[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

fn decode_html_entity(entity: &str) -> Option<char> {
    if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        return match u32::from_str_radix(hex, 16) {
            Ok(code) => char::from_u32(code),
            Err(_) => None,
        };
    }
    if let Some(dec) = entity.strip_prefix('#') {
        return match dec.parse::<u32>() {
            Ok(code) => char::from_u32(code),
            Err(_) => None,
        };
    }
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{00A0}'),
        "copy" => Some('\u{00A9}'),
        "reg" => Some('\u{00AE}'),
        "mdash" => Some('\u{2014}'),
        "ndash" => Some('\u{2013}'),
        "hellip" => Some('\u{2026}'),
        "bull" => Some('\u{2022}'),
        "middot" => Some('\u{00B7}'),
        "times" => Some('\u{00D7}'),
        "lsquo" => Some('\u{2018}'),
        "rsquo" => Some('\u{2019}'),
        "ldquo" => Some('\u{201C}'),
        "rdquo" => Some('\u{201D}'),
        "larr" => Some('\u{2190}'),
        "rarr" => Some('\u{2192}'),
        "trade" => Some('\u{2122}'),
        _ => None,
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
    fn converts_jsx_elements_fragments_attributes_and_children() {
        let src = "<Foo.Bar<string> a=\"hi\" b={1} {...props}><>text {x} {...xs}</></Foo.Bar>;";
        let allocator = Allocator::default();
        let st = SourceType::unambiguous().with_flow(true).with_jsx(true);
        let ret = Parser::new(&allocator, src, st).parse();
        assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
        let conv = Converter::new(src, None);
        let oxc::Statement::ExpressionStatement(es) = &ret.program.body[0] else {
            panic!("expected ExpressionStatement");
        };
        let converted = conv.convert_expression(&es.expression);
        match converted.deref() {
            expr::ExpressionInner::JSXElement { inner, .. } => {
                assert!(matches!(
                    inner.opening_element.name,
                    jsx::Name::MemberExpression(_)
                ));
                assert!(inner.opening_element.targs.is_some());
                assert_eq!(inner.opening_element.attributes.len(), 3);
                assert_eq!(inner.children.1.len(), 1);
                assert!(matches!(inner.children.1[0], jsx::Child::Fragment { .. }));
            }
            other => panic!("expected JSXElement, got {other:?}"),
        }
    }
}
