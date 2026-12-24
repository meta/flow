/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Conversion of class AST nodes from `flow_oxc_ast` into `flow_parser::ast::class`.

use std::sync::Arc;

use dupe::Dupe;
use flow_oxc_ast::ast as oxc;
use flow_oxc_span::GetSpan;
use flow_parser::ast::class;
use flow_parser::ast::expression as expr;
use flow_parser::ast::types;
use flow_parser::loc::Loc;

use crate::Converter;
use crate::literal;

impl<'a> Converter<'a> {
    pub fn convert_class_expression(&self, cls: &oxc::Class<'_>) -> expr::Expression<Loc, Loc> {
        expr::Expression::new(expr::ExpressionInner::Class {
            loc: self.spans.loc(cls.span),
            inner: Arc::new(self.convert_class(cls)),
        })
    }

    pub fn convert_class(&self, cls: &oxc::Class<'_>) -> class::Class<Loc, Loc> {
        let extends = cls.heritage.as_ref().map(|h| {
            let start = h.expression.span().start;
            let end = h
                .type_arguments
                .as_deref()
                .map_or(h.expression.span().end, |a| a.span.end);
            class::Extends {
                loc: self.spans.loc(flow_oxc_span::Span::new(start, end)),
                expr: self.convert_expression(&h.expression),
                targs: h
                    .type_arguments
                    .as_deref()
                    .map(|a| self.convert_type_args(a)),
                comments: None,
            }
        });
        let impl_search_start = cls
            .heritage
            .as_ref()
            .map(|h| {
                h.type_arguments
                    .as_deref()
                    .map_or(h.expression.span().end, |a| a.span.end)
            })
            .or_else(|| cls.type_parameters.as_deref().map(|tp| tp.span.end))
            .or_else(|| cls.id.as_ref().map(|id| id.span.end))
            .unwrap_or(cls.span.start);
        let implements = self.convert_class_implements(&cls.implements, impl_search_start);
        let body = class::Body {
            loc: self.spans.loc(cls.body.span),
            body: cls
                .body
                .body
                .iter()
                .map(|el| self.convert_class_element(el))
                .collect(),
            comments: None,
        };
        let decl_start = self.start_after_decorators(cls.span, &cls.decorators);
        class::Class {
            id: cls
                .id
                .as_ref()
                .map(|id| literal::convert_binding_identifier(&self.spans, id)),
            body,
            tparams: cls
                .type_parameters
                .as_deref()
                .map(|tp| self.convert_type_params(tp)),
            extends,
            implements,
            class_decorators: self.convert_decorators(&cls.decorators),
            abstract_: cls.r#abstract,
            comments: self.comments_for(flow_oxc_span::Span::new(decl_start, cls.span.end)),
        }
    }

    pub fn convert_class_implements(
        &self,
        implements: &[oxc::TSClassImplements<'_>],
        search_start: u32,
    ) -> Option<class::Implements<Loc, Loc>> {
        if implements.is_empty() {
            return None;
        }
        let first_start = implements.first().map_or(0, |i| i.span.start);
        let impl_start = crate::span::find_keyword(
            self.spans.source_text(),
            search_start,
            first_start,
            "implements",
        )
        .map_or(first_start, |s| s.start);
        let last_end = implements.last().map_or(first_start, |i| i.span.end);
        let interfaces = implements
            .iter()
            .map(|imp| class::implements::Interface {
                loc: self.spans.loc(imp.span),
                id: self.convert_ts_type_name(&imp.expression),
                targs: imp
                    .type_arguments
                    .as_deref()
                    .map(|a| self.convert_type_args(a)),
            })
            .collect();
        Some(class::Implements {
            loc: self
                .spans
                .loc(flow_oxc_span::Span::new(impl_start, last_end)),
            interfaces,
            comments: None,
        })
    }

    pub fn convert_decorators(
        &self,
        decorators: &[oxc::Decorator<'_>],
    ) -> Arc<[class::Decorator<Loc, Loc>]> {
        decorators
            .iter()
            .map(|d| class::Decorator {
                loc: self.spans.loc(d.span),
                expression: self.convert_expression(&d.expression),
                comments: self.leading_comments_for(d.span.start),
            })
            .collect()
    }

    fn convert_class_element(&self, el: &oxc::ClassElement<'_>) -> class::BodyElement<Loc, Loc> {
        match el {
            oxc::ClassElement::StaticBlock(sb) => {
                let stmts = self.without_ambient(|| {
                    sb.body.iter().map(|s| self.convert_statement(s)).collect()
                });
                class::BodyElement::StaticBlock(class::StaticBlock {
                    loc: self.spans.loc(sb.span),
                    body: stmts,
                    comments: None,
                })
            }
            oxc::ClassElement::MethodDefinition(m) => self.convert_method_definition(m),
            oxc::ClassElement::PropertyDefinition(p) => self.convert_property_definition(p),
            oxc::ClassElement::AccessorProperty(a) => self.convert_accessor_property(a),
            oxc::ClassElement::TSIndexSignature(idx) => {
                class::BodyElement::IndexSignature(self.convert_ts_index_signature(idx))
            }
            oxc::ClassElement::FlowObjectTypeIndexer(idx) => {
                class::BodyElement::IndexSignature(self.convert_flow_indexer(idx))
            }
            oxc::ClassElement::FlowObjectTypeCallProperty(call) => {
                // Only valid in `declare class` (converted in `convert_ambient_class_element`);
                // emit a synthetic property placeholder if encountered on a non-ambient class.
                let loc = self.spans.loc(call.span);
                let fn_loc = self.spans.loc(call.value.span);
                class::BodyElement::Property(class::Property {
                    loc: loc.dupe(),
                    key: expr::object::Key::Identifier(literal::make_identifier(
                        self.spans.point_loc(call.span.start),
                        "",
                    )),
                    value: class::property::Value::Uninitialized,
                    annot: types::AnnotationOrHint::Available(types::Annotation {
                        loc: fn_loc.dupe(),
                        annotation: types::Type::new(types::TypeInner::Function {
                            loc: fn_loc,
                            inner: Arc::new(self.convert_flow_function_type(&call.value)),
                        }),
                    }),
                    static_: call.r#static,
                    override_: false,
                    optional: false,
                    definite: false,
                    variance: None,
                    ts_accessibility: None,
                    decorators: Arc::from([]),
                    comments: None,
                })
            }
        }
    }

    fn convert_method_definition(
        &self,
        m: &oxc::MethodDefinition<'_>,
    ) -> class::BodyElement<Loc, Loc> {
        let loc = self.spans.loc(m.span);
        let decl_start = self.start_after_decorators(m.span, &m.decorators);
        let decl_span = flow_oxc_span::Span::new(decl_start, m.span.end);
        let kind = match m.kind {
            oxc::MethodDefinitionKind::Constructor => class::MethodKind::Constructor,
            oxc::MethodDefinitionKind::Method => class::MethodKind::Method,
            oxc::MethodDefinitionKind::Get => class::MethodKind::Get,
            oxc::MethodDefinitionKind::Set => class::MethodKind::Set,
        };
        let key = self.convert_object_property_key_with_leading(&m.key, decl_start);
        let ts_accessibility = m
            .accessibility
            .map(|acc| self.convert_ts_accessibility(acc, decl_start));

        if m.r#type == oxc::MethodDefinitionType::TSAbstractMethodDefinition {
            let trimmed_decl =
                crate::span::trim_trailing_semicolon(self.spans.source_text(), decl_span);
            let trimmed_val =
                crate::span::trim_trailing_semicolon(self.spans.source_text(), m.value.span);
            let fn_ty = self.function_to_type(&m.value);
            return class::BodyElement::AbstractMethod(class::AbstractMethod {
                loc: self.spans.loc(trimmed_decl),
                key,
                annot: (self.spans.loc(trimmed_val), fn_ty),
                override_: m.r#override,
                ts_accessibility,
                comments: self.comments_for(decl_span),
            });
        }

        if m.value.body.is_none() {
            let trimmed_decl =
                crate::span::trim_trailing_semicolon(self.spans.source_text(), decl_span);
            let trimmed_val =
                crate::span::trim_trailing_semicolon(self.spans.source_text(), m.value.span);
            let fn_loc = self.spans.loc(trimmed_val);
            let fn_ty = self.function_to_type(&m.value);
            return class::BodyElement::DeclareMethod(class::DeclareMethod {
                loc: self.spans.loc(trimmed_decl),
                kind,
                key,
                annot: types::Annotation {
                    loc: fn_loc.dupe(),
                    annotation: types::Type::new(types::TypeInner::Function {
                        loc: fn_loc,
                        inner: Arc::new(fn_ty),
                    }),
                },
                static_: m.r#static,
                override_: m.r#override,
                optional: m.optional,
                ts_accessibility,
                comments: self.comments_for(decl_span),
            });
        }

        class::BodyElement::Method(class::Method {
            loc,
            kind,
            key,
            value: (
                self.spans.loc(m.value.span),
                self.convert_function(&m.value),
            ),
            static_: m.r#static,
            override_: m.r#override,
            ts_accessibility,
            decorators: self.convert_decorators(&m.decorators),
            comments: self.comments_for(decl_span),
        })
    }

    pub(crate) fn function_to_type(&self, f: &oxc::Function<'_>) -> types::Function<Loc, Loc> {
        types::Function {
            tparams: f
                .type_parameters
                .as_deref()
                .map(|tp| self.convert_type_params(tp)),
            params: self
                .convert_formal_params_to_fn_type_params(f.this_param.as_deref(), &f.params),
            return_: self
                .convert_fn_type_return_annotation(f.return_type.as_deref(), f.params.span.end),
            comments: None,
            effect: if f.r#type == oxc::FunctionType::FlowHookDeclaration {
                flow_parser::ast::function::Effect::Hook
            } else {
                flow_parser::ast::function::Effect::Arbitrary
            },
        }
    }

    fn convert_property_definition(
        &self,
        p: &oxc::PropertyDefinition<'_>,
    ) -> class::BodyElement<Loc, Loc> {
        let loc = self.spans.loc(p.span);
        let decl_start = self.start_after_decorators(p.span, &p.decorators);
        let decl_span = flow_oxc_span::Span::new(decl_start, p.span.end);
        let annot =
            self.convert_type_annotation_or_hint(p.type_annotation.as_deref(), p.key.span().end);
        let variance = self.make_variance(decl_start, p.readonly, p.writeonly);
        let ts_accessibility = p
            .accessibility
            .map(|acc| self.convert_ts_accessibility(acc, decl_start));

        if p.r#type == oxc::PropertyDefinitionType::TSAbstractPropertyDefinition {
            return class::BodyElement::AbstractProperty(class::AbstractProperty {
                loc,
                key: self.convert_object_property_key_with_leading(&p.key, decl_start),
                annot,
                override_: p.r#override,
                ts_accessibility,
                variance,
                comments: self.comments_for(decl_span),
            });
        }

        let value = if p.declare {
            class::property::Value::Declared
        } else if let Some(init) = &p.value {
            class::property::Value::Initialized(self.convert_expression(init))
        } else {
            class::property::Value::Uninitialized
        };

        if let oxc::PropertyKey::PrivateIdentifier(priv_id) = &p.key {
            return class::BodyElement::PrivateField(class::PrivateField {
                loc,
                key: self.convert_private_identifier_with_comments(priv_id),
                value,
                annot,
                static_: p.r#static,
                override_: p.r#override,
                optional: p.optional,
                definite: p.definite,
                variance,
                ts_accessibility,
                decorators: self.convert_decorators(&p.decorators),
                comments: self.comments_for(decl_span),
            });
        }

        class::BodyElement::Property(class::Property {
            loc,
            key: self.convert_object_property_key_with_leading(&p.key, decl_start),
            value,
            annot,
            static_: p.r#static,
            override_: p.r#override,
            optional: p.optional,
            definite: p.definite,
            variance,
            ts_accessibility,
            decorators: self.convert_decorators(&p.decorators),
            comments: self.comments_for(decl_span),
        })
    }

    fn convert_accessor_property(
        &self,
        a: &oxc::AccessorProperty<'_>,
    ) -> class::BodyElement<Loc, Loc> {
        let loc = self.spans.loc(a.span);
        let decl_start = self.start_after_decorators(a.span, &a.decorators);
        let decl_span = flow_oxc_span::Span::new(decl_start, a.span.end);
        let annot =
            self.convert_type_annotation_or_hint(a.type_annotation.as_deref(), a.key.span().end);
        let value = match &a.value {
            Some(init) => class::property::Value::Initialized(self.convert_expression(init)),
            None => class::property::Value::Uninitialized,
        };
        let ts_accessibility = a
            .accessibility
            .map(|acc| self.convert_ts_accessibility(acc, decl_start));

        if let oxc::PropertyKey::PrivateIdentifier(priv_id) = &a.key {
            return class::BodyElement::PrivateField(class::PrivateField {
                loc,
                key: self.convert_private_identifier_with_comments(priv_id),
                value,
                annot,
                static_: a.r#static,
                override_: a.r#override,
                optional: false,
                definite: a.definite,
                variance: None,
                ts_accessibility,
                decorators: self.convert_decorators(&a.decorators),
                comments: self.comments_for(decl_span),
            });
        }

        class::BodyElement::Property(class::Property {
            loc,
            key: self.convert_object_property_key_with_leading(&a.key, decl_start),
            value,
            annot,
            static_: a.r#static,
            override_: a.r#override,
            optional: false,
            definite: a.definite,
            variance: None,
            ts_accessibility,
            decorators: self.convert_decorators(&a.decorators),
            comments: self.comments_for(decl_span),
        })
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
    fn converts_class_with_heritage_implements_fields_and_methods() {
        let src = "(class Foo<T> extends Bar<T> implements Baz<T> { #priv: number = 1; static x: string; get y(): number { return 1; } [k: string]: mixed; });";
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
            expr::ExpressionInner::Class { inner, .. } => {
                assert_eq!(inner.id.as_ref().map(|id| id.name.as_str()), Some("Foo"));
                assert!(inner.tparams.is_some());
                assert!(inner.extends.is_some());
                assert!(inner.implements.is_some());
                assert_eq!(inner.body.body.len(), 4);
                assert!(matches!(
                    inner.body.body[0],
                    class::BodyElement::PrivateField(_)
                ));
                assert!(matches!(
                    inner.body.body[1],
                    class::BodyElement::Property(_)
                ));
                assert!(matches!(inner.body.body[2], class::BodyElement::Method(_)));
                assert!(matches!(
                    inner.body.body[3],
                    class::BodyElement::IndexSignature(_)
                ));
            }
            other => panic!("expected Class, got {other:?}"),
        }
    }
}
