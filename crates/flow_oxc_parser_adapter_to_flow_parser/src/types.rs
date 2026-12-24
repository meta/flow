/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Conversion of Flow and TypeScript type AST nodes from `flow_oxc_ast` into `flow_parser::ast::types`.

use std::sync::Arc;

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_oxc_ast::ast as oxc;
use flow_oxc_span::GetSpan;
use flow_oxc_span::Span;
use flow_oxc_syntax::operator::UnaryOperator;
use flow_parser::ast;
use flow_parser::ast::types;
use flow_parser::loc::Loc;

use crate::Converter;
use crate::literal;

impl<'a> Converter<'a> {
    pub fn convert_type(&self, ty: &oxc::TSType<'_>) -> types::Type<Loc, Loc> {
        let loc = self.spans.loc(ty.span());
        let inner = match ty {
            oxc::TSType::TSAnyKeyword(_) => types::TypeInner::Any {
                loc,
                comments: None,
            },
            oxc::TSType::FlowMixedKeyword(_) => types::TypeInner::Mixed {
                loc,
                comments: None,
            },
            oxc::TSType::FlowEmptyKeyword(_) => types::TypeInner::Empty {
                loc,
                comments: None,
            },
            oxc::TSType::TSVoidKeyword(_) => types::TypeInner::Void {
                loc,
                comments: None,
            },
            oxc::TSType::TSNullKeyword(_) => types::TypeInner::Null {
                loc,
                comments: None,
            },
            oxc::TSType::TSNumberKeyword(_) => types::TypeInner::Number {
                loc,
                comments: None,
            },
            oxc::TSType::TSBigIntKeyword(_) => types::TypeInner::BigInt {
                loc,
                comments: None,
            },
            oxc::TSType::TSStringKeyword(_) => types::TypeInner::String {
                loc,
                comments: None,
            },
            oxc::TSType::TSBooleanKeyword(kw) => {
                let raw = if self.spans.slice(kw.span) == "bool" {
                    types::BooleanRaw::Bool
                } else {
                    types::BooleanRaw::Boolean
                };
                types::TypeInner::Boolean {
                    loc,
                    raw,
                    comments: None,
                }
            }
            oxc::TSType::TSSymbolKeyword(_) => types::TypeInner::Symbol {
                loc,
                comments: None,
            },
            oxc::TSType::TSUnknownKeyword(_) => types::TypeInner::Unknown {
                loc,
                comments: None,
            },
            oxc::TSType::TSNeverKeyword(_) => types::TypeInner::Never {
                loc,
                comments: None,
            },
            oxc::TSType::TSUndefinedKeyword(_) => types::TypeInner::Undefined {
                loc,
                comments: None,
            },
            oxc::TSType::FlowExistsType(_) => types::TypeInner::Exists {
                loc,
                comments: None,
            },
            oxc::TSType::TSObjectKeyword(_) => self.make_keyword_generic(loc, "object"),
            oxc::TSType::TSThisType(_) => self.make_keyword_generic(loc, "this"),
            oxc::TSType::TSIntrinsicKeyword(_) => self.make_keyword_generic(loc, "intrinsic"),
            oxc::TSType::FlowImplicitTypeArgument(_) => self.make_keyword_generic(loc, "_"),
            oxc::TSType::FlowNullableType(n) => types::TypeInner::Nullable {
                loc,
                inner: Arc::new(types::Nullable {
                    argument: self.convert_type(&n.type_annotation),
                    comments: None,
                }),
            },
            oxc::TSType::JSDocNullableType(n) => types::TypeInner::Nullable {
                loc,
                inner: Arc::new(types::Nullable {
                    argument: self.convert_type(&n.type_annotation),
                    comments: None,
                }),
            },
            oxc::TSType::JSDocNonNullableType(n) => {
                return self.convert_type(&n.type_annotation);
            }
            oxc::TSType::JSDocUnknownType(_) => types::TypeInner::Any {
                loc,
                comments: None,
            },
            oxc::TSType::TSParenthesizedType(p) => {
                return self.convert_type(&p.type_annotation);
            }
            oxc::TSType::TSArrayType(arr) => types::TypeInner::Array {
                loc,
                inner: Arc::new(types::Array {
                    argument: self.convert_type(&arr.element_type),
                    comments: None,
                }),
            },
            oxc::TSType::TSTupleType(tup) => self.convert_tuple_type(tup),
            oxc::TSType::TSUnionType(u) => self.convert_union_type(u),
            oxc::TSType::TSIntersectionType(i) => self.convert_intersection_type(i),
            oxc::TSType::TSConditionalType(cond) => types::TypeInner::Conditional {
                loc,
                inner: Arc::new(types::Conditional {
                    check_type: self.convert_type(&cond.check_type),
                    extends_type: self.convert_type(&cond.extends_type),
                    true_type: self.convert_type(&cond.true_type),
                    false_type: self.convert_type(&cond.false_type),
                    comments: None,
                }),
            },
            oxc::TSType::TSInferType(infer) => types::TypeInner::Infer {
                loc,
                inner: Arc::new(types::Infer {
                    tparam: self.convert_type_param(&infer.type_parameter),
                    comments: None,
                }),
            },
            oxc::TSType::TSTypeReference(tr) => {
                if self.is_flow
                    && tr.type_arguments.is_none()
                    && let oxc::TSTypeName::IdentifierReference(id) = &tr.type_name
                {
                    match id.name.as_str() {
                        "mixed" => {
                            return types::Type::new(types::TypeInner::Mixed {
                                loc,
                                comments: None,
                            });
                        }
                        "empty" => {
                            return types::Type::new(types::TypeInner::Empty {
                                loc,
                                comments: None,
                            });
                        }
                        "bool" => {
                            return types::Type::new(types::TypeInner::Boolean {
                                loc,
                                raw: types::BooleanRaw::Bool,
                                comments: None,
                            });
                        }
                        _ => {}
                    }
                }
                types::TypeInner::Generic {
                    loc,
                    inner: Arc::new(types::Generic {
                        id: self.convert_ts_type_name(&tr.type_name),
                        targs: tr
                            .type_arguments
                            .as_deref()
                            .map(|a| self.convert_type_args(a)),
                        comments: None,
                    }),
                }
            }
            oxc::TSType::TSIndexedAccessType(ia) => types::TypeInner::IndexedAccess {
                loc,
                inner: Arc::new(types::IndexedAccess {
                    object: self.convert_type(&ia.object_type),
                    index: self.convert_type(&ia.index_type),
                    comments: None,
                }),
            },
            oxc::TSType::FlowOptionalIndexedAccessType(ia) => {
                types::TypeInner::OptionalIndexedAccess {
                    loc,
                    inner: Arc::new(types::OptionalIndexedAccess {
                        indexed_access: types::IndexedAccess {
                            object: self.convert_type(&ia.object_type),
                            index: self.convert_type(&ia.index_type),
                            comments: None,
                        },
                        optional: ia.optional,
                    }),
                }
            }
            oxc::TSType::TSTypeOperatorType(op) => self.convert_type_operator(op),
            oxc::TSType::TSTypeQuery(q) => types::TypeInner::Typeof {
                loc,
                inner: Arc::new(types::Typeof {
                    argument: self.convert_type_query_expr_name(&q.expr_name),
                    targs: q
                        .type_arguments
                        .as_deref()
                        .map(|a| self.convert_type_args(a)),
                    comments: None,
                }),
            },
            oxc::TSType::TSImportType(imp) => types::TypeInner::Generic {
                loc,
                inner: Arc::new(types::Generic {
                    id: self.convert_import_type_generic_id(imp),
                    targs: imp
                        .type_arguments
                        .as_deref()
                        .map(|a| self.convert_type_args(a)),
                    comments: None,
                }),
            },
            oxc::TSType::TSLiteralType(lit) => self.convert_ts_literal_type(lit),
            oxc::TSType::TSTemplateLiteralType(tpl) => self.convert_template_literal_type(tpl),
            oxc::TSType::TSFunctionType(f) => types::TypeInner::Function {
                loc,
                inner: Arc::new(self.convert_ts_function_type(f)),
            },
            oxc::TSType::TSConstructorType(c) => types::TypeInner::ConstructorType {
                loc,
                abstract_: c.r#abstract,
                inner: Arc::new(self.convert_ts_constructor_type(c)),
            },
            oxc::TSType::FlowFunctionType(f) => types::TypeInner::Function {
                loc,
                inner: Arc::new(self.convert_flow_function_type(f)),
            },
            oxc::TSType::FlowComponentType(c) => types::TypeInner::Component {
                loc,
                inner: Arc::new(self.convert_flow_component_type(c)),
            },
            oxc::TSType::FlowRendersType(r) => types::TypeInner::Renders {
                loc,
                inner: Arc::new(self.convert_flow_renders_type(r)),
            },
            oxc::TSType::TSTypeLiteral(lit) => types::TypeInner::Object {
                loc,
                inner: Arc::new(self.convert_signatures_to_object(&lit.members, false, false)),
            },
            oxc::TSType::FlowObjectType(obj) => types::TypeInner::Object {
                loc,
                inner: Arc::new(self.convert_signatures_to_object(
                    &obj.members,
                    obj.exact,
                    obj.inexact,
                )),
            },
            oxc::TSType::FlowInterfaceType(iface) => types::TypeInner::Interface {
                loc,
                inner: Arc::new(types::Interface {
                    extends: iface
                        .extends
                        .iter()
                        .map(|h| self.convert_interface_heritage(h))
                        .collect(),
                    body: (
                        self.spans.loc(iface.body.span),
                        self.convert_signatures_to_object(&iface.body.body, false, false),
                    ),
                    comments: None,
                }),
            },
            oxc::TSType::TSMappedType(mapped) => types::TypeInner::Object {
                loc: loc.dupe(),
                inner: Arc::new(types::Object {
                    exact: false,
                    inexact: false,
                    properties: Arc::from([types::object::Property::MappedType(
                        self.convert_mapped_type(mapped),
                    )]),
                    separator: None,
                    comments: None,
                }),
            },
            oxc::TSType::TSTypePredicate(_) => {
                // Bare TSTypePredicate outside a return annotation falls back to `boolean`.
                types::TypeInner::Boolean {
                    loc,
                    raw: types::BooleanRaw::Boolean,
                    comments: None,
                }
            }
            oxc::TSType::TSNamedTupleMember(named) => {
                return self.convert_tuple_element_as_type(&named.element_type);
            }
        };
        types::Type::new(inner)
    }

    fn make_keyword_generic(&self, loc: Loc, name: &str) -> types::TypeInner<Loc, Loc> {
        types::TypeInner::Generic {
            loc: loc.dupe(),
            inner: Arc::new(types::Generic {
                id: types::generic::Identifier::Unqualified(literal::make_identifier(loc, name)),
                targs: None,
                comments: None,
            }),
        }
    }

    pub fn convert_type_annotation(
        &self,
        annot: &oxc::TSTypeAnnotation<'_>,
    ) -> types::Annotation<Loc, Loc> {
        types::Annotation {
            loc: self.spans.loc(annot.span),
            annotation: self.convert_type(&annot.type_annotation),
        }
    }

    pub fn convert_type_annotation_or_hint(
        &self,
        annot: Option<&oxc::TSTypeAnnotation<'_>>,
        missing_offset: u32,
    ) -> types::AnnotationOrHint<Loc, Loc> {
        match annot {
            Some(a) => types::AnnotationOrHint::Available(self.convert_type_annotation(a)),
            None => types::AnnotationOrHint::Missing(self.spans.point_loc(missing_offset)),
        }
    }

    pub fn convert_return_type_annotation(
        &self,
        annot: Option<&oxc::TSTypeAnnotation<'_>>,
        missing_offset: u32,
    ) -> ast::function::ReturnAnnot<Loc, Loc> {
        match annot {
            Some(a) => match &a.type_annotation {
                oxc::TSType::TSTypePredicate(pred) => {
                    ast::function::ReturnAnnot::TypeGuard(types::TypeGuardAnnotation {
                        loc: self.spans.loc(a.span),
                        guard: self.convert_type_predicate(pred),
                    })
                }
                _ => ast::function::ReturnAnnot::Available(self.convert_type_annotation(a)),
            },
            None => ast::function::ReturnAnnot::Missing(self.spans.point_loc(missing_offset)),
        }
    }

    pub fn convert_fn_type_return_annotation(
        &self,
        annot: Option<&oxc::TSTypeAnnotation<'_>>,
        missing_offset: u32,
    ) -> types::function::ReturnAnnotation<Loc, Loc> {
        match annot {
            Some(a) => match &a.type_annotation {
                oxc::TSType::TSTypePredicate(pred) => {
                    types::function::ReturnAnnotation::TypeGuard(self.convert_type_predicate(pred))
                }
                _ => types::function::ReturnAnnotation::Available(self.convert_type_annotation(a)),
            },
            None => {
                types::function::ReturnAnnotation::Missing(self.spans.point_loc(missing_offset))
            }
        }
    }

    pub fn convert_type_predicate(
        &self,
        pred: &oxc::TSTypePredicate<'_>,
    ) -> types::TypeGuard<Loc, Loc> {
        let loc = self.spans.loc(pred.span);
        let kind = if pred.asserts {
            types::TypeGuardKind::Asserts
        } else if pred.implies {
            types::TypeGuardKind::Implies
        } else {
            types::TypeGuardKind::Default
        };
        let param_ident = match &pred.parameter_name {
            oxc::TSTypePredicateName::Identifier(id) => {
                literal::convert_identifier_name(&self.spans, id)
            }
            oxc::TSTypePredicateName::This(this_ty) => {
                literal::make_identifier(self.spans.loc(this_ty.span), "this")
            }
        };
        let guard_ty = pred
            .type_annotation
            .as_deref()
            .map(|a| self.convert_type(&a.type_annotation));
        types::TypeGuard {
            loc,
            kind,
            guard: (param_ident, guard_ty),
            comments: None,
        }
    }

    pub fn convert_type_params(
        &self,
        params: &oxc::TSTypeParameterDeclaration<'_>,
    ) -> types::TypeParams<Loc, Loc> {
        types::TypeParams {
            loc: self.spans.loc(params.span),
            params: params
                .params
                .iter()
                .map(|p| self.convert_type_param(p))
                .collect(),
            comments: None,
        }
    }

    pub fn convert_type_param(
        &self,
        param: &oxc::TSTypeParameter<'_>,
    ) -> types::TypeParam<Loc, Loc> {
        let loc = self.spans.loc(param.span);
        let name = literal::convert_binding_identifier(&self.spans, &param.name);
        let (bound, bound_kind) = match &param.constraint {
            Some(c) => {
                let c_loc = self.spans.loc(c.span());
                let kind = if self.param_bound_is_colon(param.name.span.end, c.span().start) {
                    types::type_param::BoundKind::Colon
                } else {
                    types::type_param::BoundKind::Extends
                };
                (
                    types::AnnotationOrHint::Available(types::Annotation {
                        loc: c_loc,
                        annotation: self.convert_type(c),
                    }),
                    kind,
                )
            }
            None => (
                types::AnnotationOrHint::Missing(self.spans.point_loc(param.name.span.end)),
                types::type_param::BoundKind::Colon,
            ),
        };
        let variance = if param.r#in && param.out {
            Some(ast::Variance {
                loc: self.spans.point_loc(param.span.start),
                kind: ast::VarianceKind::InOut,
                comments: None,
            })
        } else if param.r#in {
            let kind = if self.spans.slice(param.span).trim_start().starts_with('-') {
                ast::VarianceKind::Minus
            } else {
                ast::VarianceKind::In
            };
            Some(ast::Variance {
                loc: self.spans.point_loc(param.span.start),
                kind,
                comments: None,
            })
        } else if param.out {
            let kind = if self.spans.slice(param.span).trim_start().starts_with('+') {
                ast::VarianceKind::Plus
            } else {
                ast::VarianceKind::Out
            };
            Some(ast::Variance {
                loc: self.spans.point_loc(param.span.start),
                kind,
                comments: None,
            })
        } else {
            None
        };
        let const_ = param.r#const.then(|| types::type_param::ConstModifier {
            loc: self.spans.point_loc(param.span.start),
            comments: None,
        });
        types::TypeParam {
            loc,
            name,
            bound,
            bound_kind,
            variance,
            default: param.default.as_ref().map(|d| self.convert_type(d)),
            const_,
        }
    }

    fn param_bound_is_colon(&self, name_end: u32, constraint_start: u32) -> bool {
        let between = self.spans.slice(Span::new(name_end, constraint_start));
        skip_ws_and_comments(between).starts_with(':')
    }

    pub fn convert_type_args(
        &self,
        args: &oxc::TSTypeParameterInstantiation<'_>,
    ) -> types::TypeArgs<Loc, Loc> {
        types::TypeArgs {
            loc: self.spans.loc(args.span),
            arguments: args.params.iter().map(|t| self.convert_type(t)).collect(),
            comments: None,
        }
    }

    pub fn convert_call_type_args(
        &self,
        args: &oxc::TSTypeParameterInstantiation<'_>,
    ) -> ast::expression::CallTypeArgs<Loc, Loc> {
        ast::expression::CallTypeArgs {
            loc: self.spans.loc(args.span),
            arguments: args
                .params
                .iter()
                .map(|t| match t {
                    oxc::TSType::FlowImplicitTypeArgument(imp) => {
                        ast::expression::CallTypeArg::Implicit(
                            ast::expression::CallTypeArgImplicit {
                                loc: self.spans.loc(imp.span),
                                comments: None,
                            },
                        )
                    }
                    other => ast::expression::CallTypeArg::Explicit(self.convert_type(other)),
                })
                .collect(),
            comments: None,
        }
    }

    pub fn convert_ts_type_name(
        &self,
        name: &oxc::TSTypeName<'_>,
    ) -> types::generic::Identifier<Loc, Loc> {
        match name {
            oxc::TSTypeName::IdentifierReference(id) => types::generic::Identifier::Unqualified(
                literal::convert_identifier_reference(&self.spans, id),
            ),
            oxc::TSTypeName::QualifiedName(q) => {
                types::generic::Identifier::Qualified(Arc::new(types::generic::Qualified {
                    loc: self.spans.loc(q.span),
                    qualification: self.convert_ts_type_name(&q.left),
                    id: literal::convert_identifier_name(&self.spans, &q.right),
                }))
            }
            oxc::TSTypeName::ThisExpression(this_expr) => types::generic::Identifier::Unqualified(
                literal::make_identifier(self.spans.loc(this_expr.span), "this"),
            ),
        }
    }

    pub fn convert_interface_heritage(
        &self,
        heritage: &oxc::TSInterfaceHeritage<'_>,
    ) -> (Loc, types::Generic<Loc, Loc>) {
        (
            self.spans.loc(heritage.span),
            types::Generic {
                id: self.convert_ts_type_name(&heritage.type_name),
                targs: heritage
                    .type_arguments
                    .as_deref()
                    .map(|a| self.convert_type_args(a)),
                comments: None,
            },
        )
    }

    fn import_type_base_span(&self, imp: &oxc::TSImportType<'_>) -> Span {
        let search_start = imp
            .options
            .as_ref()
            .map_or(imp.source.span.end, |o| o.span.end);
        let search_end = imp
            .qualifier
            .as_ref()
            .map_or(imp.span.end, |q| q.span().start);
        let base_end =
            crate::span::find_token_byte(self.spans.source_text(), search_start, search_end, b')')
                .map_or(search_end, |close| close + 1);
        Span::new(imp.span.start, base_end.max(imp.span.start))
    }

    fn convert_import_type_generic_id(
        &self,
        imp: &oxc::TSImportType<'_>,
    ) -> types::generic::Identifier<Loc, Loc> {
        let base =
            types::generic::Identifier::ImportTypeAnnot(Arc::new(types::generic::ImportType {
                loc: self.spans.loc(self.import_type_base_span(imp)),
                source: (
                    self.spans.loc(imp.source.span),
                    literal::convert_string_literal(&self.spans, &imp.source),
                ),
                comments: None,
            }));
        match &imp.qualifier {
            None => base,
            Some(q) => self.attach_import_qualifier_to_generic(imp.span.start, base, q),
        }
    }

    fn attach_import_qualifier_to_generic(
        &self,
        imp_start: u32,
        base: types::generic::Identifier<Loc, Loc>,
        qualifier: &oxc::TSImportTypeQualifier<'_>,
    ) -> types::generic::Identifier<Loc, Loc> {
        match qualifier {
            oxc::TSImportTypeQualifier::Identifier(id) => {
                types::generic::Identifier::Qualified(Arc::new(types::generic::Qualified {
                    loc: self.spans.loc(Span::new(imp_start, id.span.end)),
                    qualification: base,
                    id: literal::convert_identifier_name(&self.spans, id),
                }))
            }
            oxc::TSImportTypeQualifier::QualifiedName(q) => {
                let left = self.attach_import_qualifier_to_generic(imp_start, base, &q.left);
                types::generic::Identifier::Qualified(Arc::new(types::generic::Qualified {
                    loc: self.spans.loc(Span::new(imp_start, q.span.end)),
                    qualification: left,
                    id: literal::convert_identifier_name(&self.spans, &q.right),
                }))
            }
        }
    }

    fn convert_type_query_expr_name(
        &self,
        expr_name: &oxc::TSTypeQueryExprName<'_>,
    ) -> types::typeof_::Target<Loc, Loc> {
        match expr_name {
            oxc::TSTypeQueryExprName::IdentifierReference(id) => {
                types::typeof_::Target::Unqualified(literal::convert_identifier_reference(
                    &self.spans,
                    id,
                ))
            }
            oxc::TSTypeQueryExprName::QualifiedName(q) => {
                types::typeof_::Target::Qualified(Arc::new(types::typeof_::Qualified {
                    loc: self.spans.loc(q.span),
                    qualification: self.convert_ts_type_name_to_typeof_target(&q.left),
                    id: literal::convert_identifier_name(&self.spans, &q.right),
                }))
            }
            oxc::TSTypeQueryExprName::ThisExpression(this_expr) => {
                types::typeof_::Target::Unqualified(literal::make_identifier(
                    self.spans.loc(this_expr.span),
                    "this",
                ))
            }
            oxc::TSTypeQueryExprName::TSImportType(imp) => {
                let base = types::typeof_::Target::Import(Arc::new(types::generic::ImportType {
                    loc: self.spans.loc(self.import_type_base_span(imp)),
                    source: (
                        self.spans.loc(imp.source.span),
                        literal::convert_string_literal(&self.spans, &imp.source),
                    ),
                    comments: None,
                }));
                match &imp.qualifier {
                    None => base,
                    Some(q) => self.attach_import_qualifier_to_typeof(imp.span.start, base, q),
                }
            }
        }
    }

    fn convert_ts_type_name_to_typeof_target(
        &self,
        name: &oxc::TSTypeName<'_>,
    ) -> types::typeof_::Target<Loc, Loc> {
        match name {
            oxc::TSTypeName::IdentifierReference(id) => types::typeof_::Target::Unqualified(
                literal::convert_identifier_reference(&self.spans, id),
            ),
            oxc::TSTypeName::QualifiedName(q) => {
                types::typeof_::Target::Qualified(Arc::new(types::typeof_::Qualified {
                    loc: self.spans.loc(q.span),
                    qualification: self.convert_ts_type_name_to_typeof_target(&q.left),
                    id: literal::convert_identifier_name(&self.spans, &q.right),
                }))
            }
            oxc::TSTypeName::ThisExpression(this_expr) => types::typeof_::Target::Unqualified(
                literal::make_identifier(self.spans.loc(this_expr.span), "this"),
            ),
        }
    }

    fn attach_import_qualifier_to_typeof(
        &self,
        imp_start: u32,
        base: types::typeof_::Target<Loc, Loc>,
        qualifier: &oxc::TSImportTypeQualifier<'_>,
    ) -> types::typeof_::Target<Loc, Loc> {
        match qualifier {
            oxc::TSImportTypeQualifier::Identifier(id) => {
                types::typeof_::Target::Qualified(Arc::new(types::typeof_::Qualified {
                    loc: self.spans.loc(Span::new(imp_start, id.span.end)),
                    qualification: base,
                    id: literal::convert_identifier_name(&self.spans, id),
                }))
            }
            oxc::TSImportTypeQualifier::QualifiedName(q) => {
                let left = self.attach_import_qualifier_to_typeof(imp_start, base, &q.left);
                types::typeof_::Target::Qualified(Arc::new(types::typeof_::Qualified {
                    loc: self.spans.loc(Span::new(imp_start, q.span.end)),
                    qualification: left,
                    id: literal::convert_identifier_name(&self.spans, &q.right),
                }))
            }
        }
    }

    fn convert_type_operator(&self, op: &oxc::TSTypeOperator<'_>) -> types::TypeInner<Loc, Loc> {
        let loc = self.spans.loc(op.span);
        match op.operator {
            oxc::TSTypeOperatorOperator::Keyof => types::TypeInner::Keyof {
                loc,
                inner: Arc::new(types::Keyof {
                    argument: self.convert_type(&op.type_annotation),
                    comments: None,
                }),
            },
            oxc::TSTypeOperatorOperator::Readonly => types::TypeInner::ReadOnly {
                loc,
                inner: Arc::new(types::ReadOnly {
                    argument: self.convert_type(&op.type_annotation),
                    comments: None,
                }),
            },
            oxc::TSTypeOperatorOperator::Unique => types::TypeInner::UniqueSymbol {
                loc,
                symbol_loc: self.spans.loc(op.type_annotation.span()),
                comments: None,
            },
        }
    }

    fn convert_union_type(&self, u: &oxc::TSUnionType<'_>) -> types::TypeInner<Loc, Loc> {
        let loc = self.spans.loc(u.span);
        let mut iter = u.types.iter().map(|t| self.convert_type(t));
        let Some(first) = iter.next() else {
            return types::TypeInner::Never {
                loc,
                comments: None,
            };
        };
        let Some(second) = iter.next() else {
            return Arc::unwrap_or_clone(first.0);
        };
        let rest: Vec<_> = iter.collect();
        types::TypeInner::Union {
            loc,
            inner: Arc::new(types::Union {
                types: (first, second, rest),
                comments: None,
            }),
        }
    }

    fn convert_intersection_type(
        &self,
        i: &oxc::TSIntersectionType<'_>,
    ) -> types::TypeInner<Loc, Loc> {
        let loc = self.spans.loc(i.span);
        let mut iter = i.types.iter().map(|t| self.convert_type(t));
        let Some(first) = iter.next() else {
            return types::TypeInner::Unknown {
                loc,
                comments: None,
            };
        };
        let Some(second) = iter.next() else {
            return Arc::unwrap_or_clone(first.0);
        };
        let rest: Vec<_> = iter.collect();
        types::TypeInner::Intersection {
            loc,
            inner: Arc::new(types::Intersection {
                types: (first, second, rest),
                comments: None,
            }),
        }
    }

    fn convert_ts_literal_type(&self, lit: &oxc::TSLiteralType<'_>) -> types::TypeInner<Loc, Loc> {
        let loc = self.spans.loc(lit.span);
        match &lit.literal {
            oxc::TSLiteral::BooleanLiteral(b) => types::TypeInner::BooleanLiteral {
                loc,
                literal: literal::convert_boolean_literal(b),
            },
            oxc::TSLiteral::NumericLiteral(n) => types::TypeInner::NumberLiteral {
                loc,
                literal: literal::convert_numeric_literal(&self.spans, n),
            },
            oxc::TSLiteral::BigIntLiteral(b) => types::TypeInner::BigIntLiteral {
                loc,
                literal: literal::convert_bigint_literal(&self.spans, b),
            },
            oxc::TSLiteral::StringLiteral(s) => types::TypeInner::StringLiteral {
                loc,
                literal: literal::convert_string_literal(&self.spans, s),
            },
            oxc::TSLiteral::TemplateLiteral(tpl) => {
                let quasis = tpl
                    .quasis
                    .iter()
                    .map(|q| types::type_template_literal::Element {
                        loc: self.spans.loc(q.span),
                        value: types::type_template_literal::Value {
                            raw: FlowSmolStr::new(q.value.raw.as_str()),
                            cooked: q.value.cooked.map_or_else(
                                || FlowSmolStr::new(q.value.raw.as_str()),
                                literal::js_str_to_smol,
                            ),
                        },
                        tail: q.tail,
                    })
                    .collect();
                types::TypeInner::TemplateLiteral {
                    loc,
                    inner: Arc::new(types::TypeTemplateLiteral {
                        quasis,
                        types: Arc::from([]),
                        comments: None,
                    }),
                }
            }
            oxc::TSLiteral::UnaryExpression(unary) => {
                let is_neg = unary.operator == UnaryOperator::UnaryNegation;
                let raw = FlowSmolStr::new(self.spans.slice(unary.span));
                match &unary.argument {
                    oxc::Expression::NumericLiteral(n) => types::TypeInner::NumberLiteral {
                        loc,
                        literal: ast::NumberLiteral {
                            value: if is_neg { -n.value } else { n.value },
                            raw,
                            comments: None,
                        },
                    },
                    oxc::Expression::BigIntLiteral(b) => {
                        let parsed = b.value.as_str().parse::<i64>().ok();
                        let value =
                            parsed.and_then(|v| if is_neg { v.checked_neg() } else { Some(v) });
                        types::TypeInner::BigIntLiteral {
                            loc,
                            literal: ast::BigIntLiteral {
                                value,
                                raw,
                                comments: None,
                            },
                        }
                    }
                    _ => types::TypeInner::Any {
                        loc,
                        comments: None,
                    },
                }
            }
        }
    }

    fn convert_template_literal_type(
        &self,
        tpl: &oxc::TSTemplateLiteralType<'_>,
    ) -> types::TypeInner<Loc, Loc> {
        let loc = self.spans.loc(tpl.span);
        let quasis = tpl
            .quasis
            .iter()
            .map(|q| types::type_template_literal::Element {
                loc: self.spans.loc(q.span),
                value: types::type_template_literal::Value {
                    raw: FlowSmolStr::new(q.value.raw.as_str()),
                    cooked: q.value.cooked.map_or_else(
                        || FlowSmolStr::new(q.value.raw.as_str()),
                        literal::js_str_to_smol,
                    ),
                },
                tail: q.tail,
            })
            .collect();
        let types_vec = tpl.types.iter().map(|t| self.convert_type(t)).collect();
        types::TypeInner::TemplateLiteral {
            loc,
            inner: Arc::new(types::TypeTemplateLiteral {
                quasis,
                types: types_vec,
                comments: None,
            }),
        }
    }

    fn convert_tuple_type(&self, tup: &oxc::TSTupleType<'_>) -> types::TypeInner<Loc, Loc> {
        let loc = self.spans.loc(tup.span);
        let elements = tup
            .element_types
            .iter()
            .map(|el| self.convert_tuple_element(el))
            .collect();
        types::TypeInner::Tuple {
            loc,
            inner: Arc::new(types::Tuple {
                elements,
                inexact: tup.inexact,
                comments: None,
            }),
        }
    }

    fn convert_tuple_element(
        &self,
        el: &oxc::TSTupleElement<'_>,
    ) -> types::tuple::Element<Loc, Loc> {
        let loc = self.spans.loc(el.span());
        match el {
            oxc::TSTupleElement::TSNamedTupleMember(named) => {
                let variance =
                    self.make_variance(named.span.start, named.readonly, named.writeonly);
                types::tuple::Element::LabeledElement {
                    loc,
                    element: types::tuple::LabeledElement {
                        name: literal::convert_identifier_name(&self.spans, &named.label),
                        annot: self.convert_tuple_element_as_type(&named.element_type),
                        variance,
                        optional: named.optional,
                    },
                }
            }
            oxc::TSTupleElement::TSOptionalType(opt) => types::tuple::Element::UnlabeledElement {
                loc,
                annot: self.convert_type(&opt.type_annotation),
                optional: true,
            },
            oxc::TSTupleElement::TSRestType(rest) => match &rest.type_annotation {
                oxc::TSType::TSNamedTupleMember(named) => types::tuple::Element::SpreadElement {
                    loc,
                    element: types::tuple::SpreadElement {
                        name: Some(literal::convert_identifier_name(&self.spans, &named.label)),
                        annot: self.convert_tuple_element_as_type(&named.element_type),
                    },
                },
                other => types::tuple::Element::SpreadElement {
                    loc,
                    element: types::tuple::SpreadElement {
                        name: None,
                        annot: self.convert_type(other),
                    },
                },
            },
            other => types::tuple::Element::UnlabeledElement {
                loc,
                annot: self.convert_tuple_element_as_type(other),
                optional: false,
            },
        }
    }

    fn convert_tuple_element_as_type(&self, el: &oxc::TSTupleElement<'_>) -> types::Type<Loc, Loc> {
        match el {
            oxc::TSTupleElement::TSOptionalType(opt) => self.convert_type(&opt.type_annotation),
            oxc::TSTupleElement::TSRestType(rest) => self.convert_type(&rest.type_annotation),
            _ => match el.as_ts_type() {
                Some(ty) => self.convert_type(ty),
                None => types::Type::new(types::TypeInner::Any {
                    loc: self.spans.loc(el.span()),
                    comments: None,
                }),
            },
        }
    }

    pub fn convert_flow_function_type(
        &self,
        f: &oxc::FlowFunctionType<'_>,
    ) -> types::Function<Loc, Loc> {
        let this = f.this_param.as_deref().map(|tp| {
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
            types::function::ThisParam {
                loc: self.spans.loc(tp.span),
                annot,
                comments: None,
            }
        });
        let params: Arc<[_]> = f
            .params
            .iter()
            .map(|p| self.convert_flow_fn_type_param(p))
            .collect();
        let rest = f.rest.as_deref().map(|r| types::function::RestParam {
            loc: self.spans.loc(r.span),
            argument: self.convert_flow_fn_type_param(r),
            comments: None,
        });
        let return_ = match &f.return_type {
            oxc::TSType::TSTypePredicate(pred) => {
                types::function::ReturnAnnotation::TypeGuard(self.convert_type_predicate(pred))
            }
            other => types::function::ReturnAnnotation::Available(types::Annotation {
                loc: self.spans.loc(other.span()),
                annotation: self.convert_type(other),
            }),
        };
        let params_search_start = f
            .type_parameters
            .as_deref()
            .map_or(f.span.start, |tp| tp.span.end);
        let ret_start = f.return_type.span().start;
        let params_span = crate::span::find_token_byte(
            self.spans.source_text(),
            params_search_start,
            ret_start,
            b'(',
        )
        .and_then(|lparen| {
            let after_items = f
                .rest
                .as_deref()
                .map(|r| r.span.end)
                .or_else(|| f.params.last().map(|p| p.span.end))
                .or_else(|| f.this_param.as_deref().map(|tp| tp.span.end))
                .unwrap_or(lparen + 1);
            crate::span::find_token_byte(self.spans.source_text(), after_items, ret_start, b')')
                .map(|rparen| Span::new(lparen, rparen + 1))
        })
        .unwrap_or(f.span);
        types::Function {
            tparams: f
                .type_parameters
                .as_deref()
                .map(|tp| self.convert_type_params(tp)),
            params: types::function::Params {
                loc: self.spans.loc(params_span),
                this,
                params,
                rest,
                comments: None,
            },
            return_,
            comments: None,
            effect: if f.hook {
                ast::function::Effect::Hook
            } else {
                ast::function::Effect::Arbitrary
            },
        }
    }

    fn convert_flow_fn_type_param(
        &self,
        p: &oxc::FlowFunctionTypeParameter<'_>,
    ) -> types::function::Param<Loc, Loc> {
        let loc = self.spans.loc(p.span);
        let annot = self.convert_type(&p.type_annotation);
        let param = match &p.name {
            Some(name) => types::function::ParamKind::Labeled {
                name: literal::convert_identifier_name(&self.spans, name),
                annot,
                optional: p.optional,
            },
            None => types::function::ParamKind::Anonymous(annot),
        };
        types::function::Param { loc, param }
    }

    fn convert_ts_function_type(&self, f: &oxc::TSFunctionType<'_>) -> types::Function<Loc, Loc> {
        types::Function {
            tparams: f
                .type_parameters
                .as_deref()
                .map(|tp| self.convert_type_params(tp)),
            params: self
                .convert_formal_params_to_fn_type_params(f.this_param.as_deref(), &f.params),
            return_: self.convert_fn_type_return_annotation(Some(&f.return_type), f.span.end),
            comments: None,
            effect: ast::function::Effect::Arbitrary,
        }
    }

    fn convert_ts_constructor_type(
        &self,
        c: &oxc::TSConstructorType<'_>,
    ) -> types::Function<Loc, Loc> {
        types::Function {
            tparams: c
                .type_parameters
                .as_deref()
                .map(|tp| self.convert_type_params(tp)),
            params: self.convert_formal_params_to_fn_type_params(None, &c.params),
            return_: self.convert_fn_type_return_annotation(Some(&c.return_type), c.span.end),
            comments: None,
            effect: ast::function::Effect::Arbitrary,
        }
    }

    pub(crate) fn convert_formal_params_to_fn_type_params(
        &self,
        this_param: Option<&oxc::TSThisParameter<'_>>,
        params: &oxc::FormalParameters<'_>,
    ) -> types::function::Params<Loc, Loc> {
        let this = this_param.map(|tp| {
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
            types::function::ThisParam {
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
                let annot = p.type_annotation.as_deref().map_or_else(
                    || {
                        types::Type::new(types::TypeInner::Any {
                            loc: loc.dupe(),
                            comments: None,
                        })
                    },
                    |a| self.convert_type(&a.type_annotation),
                );
                let param_kind = match &p.pattern {
                    oxc::BindingPattern::BindingIdentifier(id) => {
                        types::function::ParamKind::Labeled {
                            name: literal::convert_binding_identifier(&self.spans, id),
                            annot,
                            optional: p.optional,
                        }
                    }
                    pat => {
                        let mut converted = self.convert_binding_pattern(
                            pat,
                            p.type_annotation.as_deref(),
                            p.optional,
                        );
                        if p.type_annotation.is_none() {
                            let any_annot = types::AnnotationOrHint::Available(types::Annotation {
                                loc: loc.dupe(),
                                annotation: types::Type::new(types::TypeInner::Any {
                                    loc: loc.dupe(),
                                    comments: None,
                                }),
                            });
                            converted = attach_missing_pattern_annot(converted, any_annot);
                        }
                        types::function::ParamKind::Destructuring(converted)
                    }
                };
                types::function::Param {
                    loc,
                    param: param_kind,
                }
            })
            .collect();
        let rest = params.rest.as_deref().map(|r| {
            let loc = self.spans.loc(r.span);
            let annot = r.type_annotation.as_deref().map_or_else(
                || {
                    types::Type::new(types::TypeInner::Any {
                        loc: loc.dupe(),
                        comments: None,
                    })
                },
                |a| self.convert_type(&a.type_annotation),
            );
            let param_kind = match &r.rest.argument {
                oxc::BindingPattern::BindingIdentifier(id) => types::function::ParamKind::Labeled {
                    name: literal::convert_binding_identifier(&self.spans, id),
                    annot,
                    optional: false,
                },
                pat => {
                    let mut converted =
                        self.convert_binding_pattern(pat, r.type_annotation.as_deref(), false);
                    if r.type_annotation.is_none() {
                        let any_annot = types::AnnotationOrHint::Available(types::Annotation {
                            loc: loc.dupe(),
                            annotation: types::Type::new(types::TypeInner::Any {
                                loc: loc.dupe(),
                                comments: None,
                            }),
                        });
                        converted = attach_missing_pattern_annot(converted, any_annot);
                    }
                    types::function::ParamKind::Destructuring(converted)
                }
            };
            types::function::RestParam {
                loc: loc.dupe(),
                argument: types::function::Param {
                    loc,
                    param: param_kind,
                },
                comments: None,
            }
        });
        types::function::Params {
            loc: self.spans.loc(params.span),
            this,
            params: items,
            rest,
            comments: None,
        }
    }

    pub fn convert_flow_component_param_name(
        &self,
        name: &oxc::FlowComponentParameterName<'_>,
    ) -> ast::statement::component_params::ParamName<Loc, Loc> {
        match name {
            oxc::FlowComponentParameterName::Identifier(id) => {
                ast::statement::component_params::ParamName::Identifier(
                    self.convert_identifier_name_with_comments(id),
                )
            }
            oxc::FlowComponentParameterName::StringLiteral(s) => {
                let mut lit = literal::convert_string_literal(&self.spans, s);
                lit.comments = self.leading_comments_for(s.span.start);
                ast::statement::component_params::ParamName::StringLiteral((
                    self.spans.loc(s.span),
                    lit,
                ))
            }
        }
    }

    pub fn convert_flow_renders_type(
        &self,
        r: &oxc::FlowRendersType<'_>,
    ) -> types::Renders<Loc, Loc> {
        let (variant, op_len) = match r.operator {
            oxc::FlowRendersOperator::Normal => {
                (types::RendersVariant::Normal, "renders".len() as u32)
            }
            oxc::FlowRendersOperator::Maybe => {
                (types::RendersVariant::Maybe, "renders?".len() as u32)
            }
            oxc::FlowRendersOperator::Star => {
                (types::RendersVariant::Star, "renders*".len() as u32)
            }
        };
        types::Renders {
            operator_loc: self.spans.loc(Span::sized(r.span.start, op_len)),
            argument: self.convert_type(&r.type_annotation),
            comments: None,
            variant,
        }
    }

    pub fn convert_component_renders_annotation(
        &self,
        renders: Option<&oxc::FlowRendersType<'_>>,
        missing_offset: u32,
    ) -> types::ComponentRendersAnnotation<Loc, Loc> {
        match renders {
            Some(r) => types::ComponentRendersAnnotation::AvailableRenders(
                self.spans.loc(r.span),
                self.convert_flow_renders_type(r),
            ),
            None => types::ComponentRendersAnnotation::MissingRenders(
                self.spans.point_loc(missing_offset),
            ),
        }
    }

    fn convert_flow_component_type(
        &self,
        c: &oxc::FlowComponentType<'_>,
    ) -> types::Component<Loc, Loc> {
        let params: Arc<[_]> = c
            .params
            .iter()
            .map(|p| types::component_params::Param {
                loc: self.spans.loc(p.span),
                name: self.convert_flow_component_param_name(&p.name),
                annot: types::Annotation {
                    loc: self.spans.loc(p.type_annotation.span()),
                    annotation: self.convert_type(&p.type_annotation),
                },
                optional: p.optional,
            })
            .collect();
        let rest = c
            .rest
            .as_deref()
            .map(|r| types::component_params::RestParam {
                loc: self.spans.loc(r.span),
                argument: r
                    .argument
                    .as_ref()
                    .map(|id| literal::convert_identifier_name(&self.spans, id)),
                annot: self.convert_type(&r.type_annotation),
                optional: r.optional,
                comments: None,
            });
        let params_start = c
            .type_parameters
            .as_deref()
            .map_or(c.span.start, |tp| tp.span.end);
        let params_end = c.renders.as_deref().map_or(c.span.end, |r| r.span.start);
        types::Component {
            tparams: c
                .type_parameters
                .as_deref()
                .map(|tp| self.convert_type_params(tp)),
            params: types::component_params::Params {
                loc: self
                    .spans
                    .loc(Span::new(params_start, params_end.max(params_start))),
                params,
                rest,
                comments: None,
            },
            renders: self.convert_component_renders_annotation(c.renders.as_deref(), c.span.end),
            comments: None,
        }
    }

    pub fn convert_signatures_to_object(
        &self,
        members: &[oxc::TSSignature<'_>],
        exact: bool,
        inexact: bool,
    ) -> types::Object<Loc, Loc> {
        let properties = members
            .iter()
            .map(|sig| self.convert_ts_signature(sig))
            .collect();
        let separator = members.iter().find_map(|sig| {
            let slice = self.spans.slice(sig.span()).trim_end();
            if slice.ends_with(',') {
                Some(types::object::Separator::Comma)
            } else if slice.ends_with(';') {
                Some(types::object::Separator::Semicolon)
            } else {
                None
            }
        });
        types::Object {
            exact,
            inexact,
            properties,
            separator,
            comments: None,
        }
    }

    pub fn convert_ts_signature(
        &self,
        sig: &oxc::TSSignature<'_>,
    ) -> types::object::Property<Loc, Loc> {
        match sig {
            oxc::TSSignature::TSPropertySignature(prop) => {
                let loc = self.spans.loc(crate::span::trim_trailing_member_separator(
                    self.spans.source_text(),
                    prop.span,
                ));
                let variance = self.make_variance(prop.span.start, prop.readonly, false);
                let value = types::object::PropertyValue::Init(
                    prop.type_annotation
                        .as_deref()
                        .map(|a| self.convert_type(&a.type_annotation)),
                );
                types::object::Property::NormalProperty(types::object::NormalProperty {
                    loc,
                    key: self.convert_object_property_key_with_leading(&prop.key, prop.span.start),
                    value,
                    optional: prop.optional,
                    static_: false,
                    proto: false,
                    method: false,
                    abstract_: false,
                    override_: false,
                    variance,
                    ts_accessibility: None,
                    init: None,
                    comments: self.leading_comments_for(prop.span.start),
                })
            }
            oxc::TSSignature::TSMethodSignature(method) => {
                let loc = self.spans.loc(crate::span::trim_trailing_member_separator(
                    self.spans.source_text(),
                    method.span,
                ));
                let fn_ty = types::Function {
                    tparams: method
                        .type_parameters
                        .as_deref()
                        .map(|tp| self.convert_type_params(tp)),
                    params: self.convert_formal_params_to_fn_type_params(
                        method.this_param.as_deref(),
                        &method.params,
                    ),
                    return_: self.convert_fn_type_return_annotation(
                        method.return_type.as_deref(),
                        method.span.end,
                    ),
                    comments: None,
                    effect: ast::function::Effect::Arbitrary,
                };
                let (value, is_method) = match method.kind {
                    oxc::TSMethodSignatureKind::Method => (
                        types::object::PropertyValue::Init(Some(types::Type::new(
                            types::TypeInner::Function {
                                loc: loc.dupe(),
                                inner: Arc::new(fn_ty),
                            },
                        ))),
                        true,
                    ),
                    oxc::TSMethodSignatureKind::Get => {
                        (types::object::PropertyValue::Get(loc.dupe(), fn_ty), false)
                    }
                    oxc::TSMethodSignatureKind::Set => {
                        (types::object::PropertyValue::Set(loc.dupe(), fn_ty), false)
                    }
                };
                types::object::Property::NormalProperty(types::object::NormalProperty {
                    loc,
                    key: self
                        .convert_object_property_key_with_leading(&method.key, method.span.start),
                    value,
                    optional: method.optional,
                    static_: false,
                    proto: false,
                    method: is_method,
                    abstract_: false,
                    override_: false,
                    variance: None,
                    ts_accessibility: None,
                    init: None,
                    comments: self.leading_comments_for(method.span.start),
                })
            }
            oxc::TSSignature::TSCallSignatureDeclaration(call) => {
                let loc = self.spans.loc(call.span);
                let fn_ty = types::Function {
                    tparams: call
                        .type_parameters
                        .as_deref()
                        .map(|tp| self.convert_type_params(tp)),
                    params: self.convert_formal_params_to_fn_type_params(
                        call.this_param.as_deref(),
                        &call.params,
                    ),
                    return_: self.convert_fn_type_return_annotation(
                        call.return_type.as_deref(),
                        call.span.end,
                    ),
                    comments: None,
                    effect: ast::function::Effect::Arbitrary,
                };
                types::object::Property::CallProperty(types::object::CallProperty {
                    loc: loc.dupe(),
                    value: (loc, fn_ty),
                    static_: false,
                    comments: None,
                })
            }
            oxc::TSSignature::TSConstructSignatureDeclaration(ctor) => {
                let loc = self.spans.loc(ctor.span);
                let fn_ty = types::Function {
                    tparams: ctor
                        .type_parameters
                        .as_deref()
                        .map(|tp| self.convert_type_params(tp)),
                    params: self.convert_formal_params_to_fn_type_params(None, &ctor.params),
                    return_: self.convert_fn_type_return_annotation(
                        ctor.return_type.as_deref(),
                        ctor.span.end,
                    ),
                    comments: None,
                    effect: ast::function::Effect::Arbitrary,
                };
                types::object::Property::NormalProperty(types::object::NormalProperty {
                    loc: loc.dupe(),
                    key: ast::expression::object::Key::Identifier(literal::make_identifier(
                        self.spans.point_loc(ctor.span.start),
                        "new",
                    )),
                    value: types::object::PropertyValue::Init(Some(types::Type::new(
                        types::TypeInner::Function {
                            loc,
                            inner: Arc::new(fn_ty),
                        },
                    ))),
                    optional: false,
                    static_: false,
                    proto: false,
                    method: true,
                    abstract_: false,
                    override_: false,
                    variance: None,
                    ts_accessibility: None,
                    init: None,
                    comments: self.leading_comments_for(ctor.span.start),
                })
            }
            oxc::TSSignature::TSIndexSignature(idx) => {
                types::object::Property::Indexer(self.convert_ts_index_signature(idx))
            }
            oxc::TSSignature::FlowObjectTypeProperty(prop) => {
                let loc = self.spans.loc(crate::span::trim_trailing_member_separator(
                    self.spans.source_text(),
                    prop.span,
                ));
                let variance = self.make_variance(prop.span.start, prop.readonly, prop.writeonly);
                let ts_accessibility = prop
                    .accessibility
                    .map(|acc| self.convert_ts_accessibility(acc, prop.span.start));
                let value = match prop.kind {
                    oxc::FlowObjectTypePropertyKind::Init => {
                        let converted = prop.value.as_ref().map(|v| {
                            if prop.method
                                && let oxc::TSType::FlowFunctionType(f) = v
                            {
                                // `flow_type_sig` pushes `fn_loc` before `key.loc` for methods,
                                // requiring `fn_loc` to start at `prop.span.start` (matching `flow_parser`).
                                types::Type::new(types::TypeInner::Function {
                                    loc: loc.dupe(),
                                    inner: Arc::new(self.convert_flow_function_type(f)),
                                })
                            } else {
                                self.convert_type(v)
                            }
                        });
                        types::object::PropertyValue::Init(converted)
                    }
                    oxc::FlowObjectTypePropertyKind::Get => {
                        let (_, fn_ty) =
                            self.extract_accessor_function(prop.value.as_ref(), prop.span);
                        types::object::PropertyValue::Get(loc.dupe(), fn_ty)
                    }
                    oxc::FlowObjectTypePropertyKind::Set => {
                        let (_, fn_ty) =
                            self.extract_accessor_function(prop.value.as_ref(), prop.span);
                        types::object::PropertyValue::Set(loc.dupe(), fn_ty)
                    }
                };
                types::object::Property::NormalProperty(types::object::NormalProperty {
                    loc,
                    key: self.convert_object_property_key_with_leading(&prop.key, prop.span.start),
                    value,
                    optional: prop.optional,
                    static_: prop.r#static,
                    proto: prop.proto,
                    method: prop.method,
                    abstract_: prop.r#abstract,
                    override_: prop.r#override,
                    variance,
                    ts_accessibility,
                    init: None,
                    comments: self.leading_comments_for(prop.span.start),
                })
            }
            oxc::TSSignature::FlowObjectTypeSpreadProperty(spread) => {
                types::object::Property::SpreadProperty(types::object::SpreadProperty {
                    loc: self.spans.loc(spread.span),
                    argument: self.convert_type(&spread.argument),
                    comments: None,
                })
            }
            oxc::TSSignature::FlowObjectTypeIndexer(idx) => {
                types::object::Property::Indexer(self.convert_flow_indexer(idx))
            }
            oxc::TSSignature::FlowObjectTypeCallProperty(call) => {
                let loc = self.spans.loc(crate::span::trim_trailing_member_separator(
                    self.spans.source_text(),
                    call.span,
                ));
                let fn_loc = self.spans.loc(crate::span::trim_trailing_member_separator(
                    self.spans.source_text(),
                    call.value.span,
                ));
                types::object::Property::CallProperty(types::object::CallProperty {
                    loc,
                    value: (fn_loc, self.convert_flow_function_type(&call.value)),
                    static_: call.r#static,
                    comments: None,
                })
            }
            oxc::TSSignature::FlowObjectTypeInternalSlot(slot) => {
                types::object::Property::InternalSlot(types::object::InternalSlot {
                    loc: self.spans.loc(slot.span),
                    id: literal::convert_identifier_name(&self.spans, &slot.id),
                    value: self.convert_type(&slot.value),
                    optional: slot.optional,
                    static_: slot.r#static,
                    method: slot.method,
                    comments: None,
                })
            }
        }
    }

    pub fn convert_ts_index_signature(
        &self,
        idx: &oxc::TSIndexSignature<'_>,
    ) -> types::object::Indexer<Loc, Loc> {
        let loc = self.spans.loc(crate::span::trim_trailing_member_separator(
            self.spans.source_text(),
            idx.span,
        ));
        let variance = self.make_variance(idx.span.start, idx.readonly, false);
        let id_span = Span::sized(idx.parameter.span.start, idx.parameter.name.len() as u32);
        types::object::Indexer {
            loc,
            id: Some(literal::make_identifier(
                self.spans.loc(id_span),
                idx.parameter.name.as_str(),
            )),
            key: self.convert_type(&idx.parameter.type_annotation.type_annotation),
            value: self.convert_type(&idx.type_annotation.type_annotation),
            static_: idx.r#static,
            variance,
            optional: false,
            comments: None,
        }
    }

    pub fn convert_flow_indexer(
        &self,
        idx: &oxc::FlowObjectTypeIndexer<'_>,
    ) -> types::object::Indexer<Loc, Loc> {
        let loc = self.spans.loc(idx.span);
        let variance = self.make_variance(idx.span.start, idx.readonly, idx.writeonly);
        types::object::Indexer {
            loc,
            id: idx
                .id
                .as_ref()
                .map(|id| literal::convert_identifier_name(&self.spans, id)),
            key: self.convert_type(&idx.key),
            value: self.convert_type(&idx.value),
            static_: idx.r#static,
            variance,
            optional: idx.optional,
            comments: None,
        }
    }

    fn extract_accessor_function(
        &self,
        value: Option<&oxc::TSType<'_>>,
        fallback_span: Span,
    ) -> (Loc, types::Function<Loc, Loc>) {
        match value {
            Some(oxc::TSType::FlowFunctionType(f)) => {
                (self.spans.loc(f.span), self.convert_flow_function_type(f))
            }
            Some(oxc::TSType::TSFunctionType(f)) => {
                (self.spans.loc(f.span), self.convert_ts_function_type(f))
            }
            Some(other) => {
                let loc = self.spans.loc(other.span());
                let fn_ty = types::Function {
                    tparams: None,
                    params: types::function::Params {
                        loc: loc.dupe(),
                        this: None,
                        params: Arc::from([]),
                        rest: None,
                        comments: None,
                    },
                    return_: types::function::ReturnAnnotation::Available(types::Annotation {
                        loc: loc.dupe(),
                        annotation: self.convert_type(other),
                    }),
                    comments: None,
                    effect: ast::function::Effect::Arbitrary,
                };
                (loc, fn_ty)
            }
            None => {
                let loc = self.spans.loc(fallback_span);
                let fn_ty = types::Function {
                    tparams: None,
                    params: types::function::Params {
                        loc: loc.dupe(),
                        this: None,
                        params: Arc::from([]),
                        rest: None,
                        comments: None,
                    },
                    return_: types::function::ReturnAnnotation::Missing(loc.dupe()),
                    comments: None,
                    effect: ast::function::Effect::Arbitrary,
                };
                (loc, fn_ty)
            }
        }
    }

    fn convert_mapped_type(
        &self,
        mapped: &oxc::TSMappedType<'_>,
    ) -> types::object::MappedType<Loc, Loc> {
        let source = self.spans.source_text();
        let bytes = source.as_bytes();
        let inner_base = if bytes.get(mapped.span.start as usize) == Some(&b'{') {
            mapped.span.start.saturating_add(1)
        } else {
            mapped.span.start
        };
        let inner_limit = if mapped.span.end > inner_base
            && bytes.get((mapped.span.end - 1) as usize) == Some(&b'}')
        {
            mapped.span.end - 1
        } else {
            mapped.span.end.max(inner_base)
        };
        let inner = source
            .get(inner_base as usize..inner_limit as usize)
            .unwrap_or("");
        let after_open = skip_ws_and_comments(inner);
        let prop_start = inner_base + (inner.len() - after_open.len()) as u32;
        let prop_end = mapped.type_annotation.as_ref().map_or_else(
            || {
                let trimmed_len = inner
                    .trim_end_matches(|c: char| c.is_whitespace() || c == ';' || c == ',')
                    .len();
                inner_base + trimmed_len as u32
            },
            |t| t.span().end,
        );
        let loc = self
            .spans
            .loc(Span::new(prop_start, prop_end.max(prop_start)));
        let key_loc = self.spans.loc(mapped.key.span);
        let key_tparam = types::TypeParam {
            loc: key_loc.dupe(),
            name: literal::convert_binding_identifier(&self.spans, &mapped.key),
            bound: types::AnnotationOrHint::Missing(self.spans.point_loc(mapped.key.span.end)),
            bound_kind: types::type_param::BoundKind::Colon,
            variance: None,
            default: None,
            const_: None,
        };
        let prop_type = mapped.type_annotation.as_ref().map_or_else(
            || {
                types::Type::new(types::TypeInner::Any {
                    loc: loc.dupe(),
                    comments: None,
                })
            },
            |t| self.convert_type(t),
        );
        let keyword_loc_after = |start_offset: u32, skip_sign: bool, keyword: &str| -> Loc {
            let rest = source.get(start_offset as usize..).unwrap_or("");
            let after_sign = if skip_sign {
                rest.strip_prefix(['+', '-']).unwrap_or(rest)
            } else {
                rest
            };
            let after_ws = skip_ws_and_comments(after_sign);
            let kw_start = start_offset + (rest.len() - after_ws.len()) as u32;
            let kw_len = if after_ws.starts_with(keyword) {
                keyword.len() as u32
            } else {
                0
            };
            self.spans.loc(Span::new(kw_start, kw_start + kw_len))
        };
        let (variance, variance_op) = if mapped.writeonly {
            if let Some(after_sign) = after_open.strip_prefix('+')
                && skip_ws_and_comments(after_sign).starts_with("writeonly")
            {
                (
                    Some(ast::Variance {
                        loc: keyword_loc_after(prop_start, true, "writeonly"),
                        kind: ast::VarianceKind::Writeonly,
                        comments: None,
                    }),
                    Some(types::object::MappedTypeVarianceOp::Add),
                )
            } else if let Some(after_sign) = after_open.strip_prefix('-')
                && skip_ws_and_comments(after_sign).starts_with("writeonly")
            {
                (
                    Some(ast::Variance {
                        loc: keyword_loc_after(prop_start, true, "writeonly"),
                        kind: ast::VarianceKind::Writeonly,
                        comments: None,
                    }),
                    Some(types::object::MappedTypeVarianceOp::Remove),
                )
            } else {
                let (kind, kw_len) = if after_open.starts_with("writeonly") {
                    (ast::VarianceKind::Writeonly, "writeonly".len() as u32)
                } else if after_open.starts_with('-') {
                    (ast::VarianceKind::Minus, 1)
                } else {
                    (ast::VarianceKind::Writeonly, 0)
                };
                (
                    Some(ast::Variance {
                        loc: self.spans.loc(Span::new(prop_start, prop_start + kw_len)),
                        kind,
                        comments: None,
                    }),
                    None,
                )
            }
        } else {
            match mapped.readonly {
                None => (None, None),
                Some(oxc::TSMappedTypeModifierOperator::True) => (
                    Some(ast::Variance {
                        loc: keyword_loc_after(prop_start, false, "readonly"),
                        kind: ast::VarianceKind::Readonly,
                        comments: None,
                    }),
                    None,
                ),
                Some(oxc::TSMappedTypeModifierOperator::Plus) => (
                    Some(ast::Variance {
                        loc: keyword_loc_after(prop_start, true, "readonly"),
                        kind: ast::VarianceKind::Readonly,
                        comments: None,
                    }),
                    Some(types::object::MappedTypeVarianceOp::Add),
                ),
                Some(oxc::TSMappedTypeModifierOperator::Minus) => (
                    Some(ast::Variance {
                        loc: keyword_loc_after(prop_start, true, "readonly"),
                        kind: ast::VarianceKind::Readonly,
                        comments: None,
                    }),
                    Some(types::object::MappedTypeVarianceOp::Remove),
                ),
            }
        };
        let optional = match mapped.optional {
            None => types::object::MappedTypeOptionalFlag::NoOptionalFlag,
            Some(oxc::TSMappedTypeModifierOperator::True) => {
                types::object::MappedTypeOptionalFlag::Optional
            }
            Some(oxc::TSMappedTypeModifierOperator::Plus) => {
                types::object::MappedTypeOptionalFlag::PlusOptional
            }
            Some(oxc::TSMappedTypeModifierOperator::Minus) => {
                types::object::MappedTypeOptionalFlag::MinusOptional
            }
        };
        types::object::MappedType {
            loc,
            key_tparam,
            prop_type,
            source_type: self.convert_type(&mapped.constraint),
            name_type: mapped.name_type.as_ref().map(|t| self.convert_type(t)),
            variance,
            variance_op,
            optional,
            comments: None,
        }
    }

    pub fn convert_ts_accessibility(
        &self,
        acc: oxc::TSAccessibility,
        offset: u32,
    ) -> ast::class::ts_accessibility::TSAccessibility<Loc> {
        let (kind, kw) = match acc {
            oxc::TSAccessibility::Public => (ast::class::ts_accessibility::Kind::Public, "public"),
            oxc::TSAccessibility::Protected => {
                (ast::class::ts_accessibility::Kind::Protected, "protected")
            }
            oxc::TSAccessibility::Private => {
                (ast::class::ts_accessibility::Kind::Private, "private")
            }
        };
        let source = self.spans.source_text();
        let loc = crate::span::find_keyword(source, offset, source.len() as u32, kw)
            .map_or_else(|| self.spans.point_loc(offset), |sp| self.spans.loc(sp));
        ast::class::ts_accessibility::TSAccessibility {
            loc,
            kind,
            comments: None,
        }
    }

    pub(crate) fn make_variance(
        &self,
        offset: u32,
        readonly: bool,
        writeonly: bool,
    ) -> Option<ast::Variance<Loc>> {
        if !readonly && !writeonly {
            return None;
        }
        let rest = self
            .spans
            .source_text()
            .get(offset as usize..)
            .unwrap_or("");
        let trimmed = skip_leading_modifiers(rest);
        let variance_offset = offset + (rest.len() - trimmed.len()) as u32;
        let (kind, len) = if readonly {
            if trimmed.starts_with('+') {
                (ast::VarianceKind::Plus, 1)
            } else if trimmed.starts_with("readonly") {
                (ast::VarianceKind::Readonly, "readonly".len() as u32)
            } else {
                (ast::VarianceKind::Readonly, 0)
            }
        } else if trimmed.starts_with('-') {
            (ast::VarianceKind::Minus, 1)
        } else if trimmed.starts_with("writeonly") {
            (ast::VarianceKind::Writeonly, "writeonly".len() as u32)
        } else {
            (ast::VarianceKind::Writeonly, 0)
        };
        Some(ast::Variance {
            loc: self
                .spans
                .loc(Span::new(variance_offset, variance_offset + len)),
            kind,
            comments: self.leading_comments_for(variance_offset),
        })
    }
}

fn skip_ws_and_comments(s: &str) -> &str {
    let offset = crate::span::skip_ws_and_comments(s, 0) as usize;
    s.get(offset..).unwrap_or("")
}

fn skip_leading_modifiers(mut s: &str) -> &str {
    const MODIFIERS: &[&str] = &[
        "static",
        "proto",
        "public",
        "private",
        "protected",
        "abstract",
        "override",
        "declare",
    ];
    loop {
        s = skip_ws_and_comments(s);
        let mut matched = false;
        for kw in MODIFIERS {
            if let Some(after) = s.strip_prefix(kw)
                && after
                    .chars()
                    .next()
                    .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '$'))
            {
                s = after;
                matched = true;
                break;
            }
        }
        if !matched {
            return s;
        }
    }
}

fn attach_missing_pattern_annot(
    pat: ast::pattern::Pattern<Loc, Loc>,
    annot: types::AnnotationOrHint<Loc, Loc>,
) -> ast::pattern::Pattern<Loc, Loc> {
    match pat {
        ast::pattern::Pattern::Object { loc, inner } => ast::pattern::Pattern::Object {
            loc,
            inner: Arc::new(ast::pattern::Object {
                properties: inner.properties.dupe(),
                annot,
                optional: inner.optional,
                comments: inner.comments.dupe(),
            }),
        },
        ast::pattern::Pattern::Array { loc, inner } => ast::pattern::Pattern::Array {
            loc,
            inner: Arc::new(ast::pattern::Array {
                elements: inner.elements.dupe(),
                annot,
                optional: inner.optional,
                comments: inner.comments.dupe(),
            }),
        },
        ast::pattern::Pattern::Identifier { loc, inner } => ast::pattern::Pattern::Identifier {
            loc,
            inner: Arc::new(ast::pattern::Identifier {
                name: inner.name.dupe(),
                annot,
                optional: inner.optional,
            }),
        },
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Deref;

    use flow_oxc_allocator::Allocator;
    use flow_oxc_parser::Parser;
    use flow_oxc_span::SourceType;

    use super::*;

    fn parse_flow_type_alias(src: &str) -> types::Type<Loc, Loc> {
        let allocator = Allocator::default();
        let st = SourceType::unambiguous().with_flow(true).with_jsx(true);
        let ret = Parser::new(&allocator, src, st).parse();
        assert!(
            ret.diagnostics.is_empty(),
            "unexpected diagnostics for `{src}`: {:?}",
            ret.diagnostics
        );
        let conv = Converter::new(src, None);
        let oxc::Statement::TSTypeAliasDeclaration(alias) = &ret.program.body[0] else {
            panic!("expected TSTypeAliasDeclaration for `{src}`");
        };
        conv.convert_type(&alias.type_annotation)
    }

    #[test]
    fn converts_primitive_and_flow_keyword_types() {
        assert!(matches!(
            parse_flow_type_alias("type T = mixed;").deref(),
            types::TypeInner::Mixed { .. }
        ));
        assert!(matches!(
            parse_flow_type_alias("type T = empty;").deref(),
            types::TypeInner::Empty { .. }
        ));
        assert!(matches!(
            parse_flow_type_alias("type T = ?string;").deref(),
            types::TypeInner::Nullable { .. }
        ));
        assert!(matches!(
            parse_flow_type_alias("type T = bool;").deref(),
            types::TypeInner::Boolean {
                raw: types::BooleanRaw::Bool,
                ..
            }
        ));
        assert!(matches!(
            parse_flow_type_alias("type T = boolean;").deref(),
            types::TypeInner::Boolean {
                raw: types::BooleanRaw::Boolean,
                ..
            }
        ));
    }

    #[test]
    fn converts_flow_object_tuple_function_component_and_renders_types() {
        match parse_flow_type_alias(
            "type O = { readonly a: number, ...B, [k: string]: mixed, ... };",
        )
        .deref()
        {
            types::TypeInner::Object { inner, .. } => {
                assert!(!inner.exact);
                assert!(inner.inexact);
                assert_eq!(inner.properties.len(), 3);
                assert!(matches!(
                    inner.properties[0],
                    types::object::Property::NormalProperty(_)
                ));
                assert!(matches!(
                    inner.properties[1],
                    types::object::Property::SpreadProperty(_)
                ));
                assert!(matches!(
                    inner.properties[2],
                    types::object::Property::Indexer(_)
                ));
            }
            other => panic!("expected Object, got {other:?}"),
        }

        match parse_flow_type_alias("type T = [readonly x: number, ...Array<string>, ...];").deref()
        {
            types::TypeInner::Tuple { inner, .. } => {
                assert!(inner.inexact);
                assert_eq!(inner.elements.len(), 2);
                assert!(matches!(
                    inner.elements[0],
                    types::tuple::Element::LabeledElement { .. }
                ));
                assert!(matches!(
                    inner.elements[1],
                    types::tuple::Element::SpreadElement { .. }
                ));
            }
            other => panic!("expected Tuple, got {other:?}"),
        }

        match parse_flow_type_alias("type H = hook (x: number) => string;").deref() {
            types::TypeInner::Function { inner, .. } => {
                assert_eq!(inner.effect, ast::function::Effect::Hook);
                assert_eq!(inner.params.params.len(), 1);
            }
            other => panic!("expected Function, got {other:?}"),
        }

        match parse_flow_type_alias(
            "type C = component(foo: string, ...rest: Props) renders? Item;",
        )
        .deref()
        {
            types::TypeInner::Component { inner, .. } => {
                assert_eq!(inner.params.params.len(), 1);
                assert!(inner.params.rest.is_some());
                assert!(matches!(
                    inner.renders,
                    types::ComponentRendersAnnotation::AvailableRenders(
                        _,
                        types::Renders {
                            variant: types::RendersVariant::Maybe,
                            ..
                        }
                    )
                ));
            }
            other => panic!("expected Component, got {other:?}"),
        }
    }

    #[test]
    fn converts_conditional_mapped_indexed_typeof_and_literal_types() {
        assert!(matches!(
            parse_flow_type_alias("type C<T> = T extends Array<infer U> ? U : never;").deref(),
            types::TypeInner::Conditional { .. }
        ));
        assert!(matches!(
            parse_flow_type_alias("type M<T> = { readonly [K in keyof T]?: T[K] };").deref(),
            types::TypeInner::Object { .. }
        ));
        for (src, expected_op) in [
            (
                "type W<T> = { +writeonly [K in keyof T]: T[K] };",
                Some(types::object::MappedTypeVarianceOp::Add),
            ),
            (
                "type RW<T> = { -writeonly [K in keyof T]: number };",
                Some(types::object::MappedTypeVarianceOp::Remove),
            ),
        ] {
            let ty = parse_flow_type_alias(src);
            if let types::TypeInner::Object { inner, .. } = ty.deref()
                && let types::object::Property::MappedType(m) = &inner.properties[0]
            {
                assert_eq!(m.variance_op, expected_op, "{src}");
                assert_eq!(
                    m.variance.as_ref().map(|v| v.kind.clone()),
                    Some(ast::VarianceKind::Writeonly),
                    "{src}"
                );
            } else {
                panic!("expected MappedType for {src}");
            }
        }
        let idx_ty = parse_flow_type_alias("type T = { [key: string]: number; };");
        if let types::TypeInner::Object { inner, .. } = idx_ty.deref()
            && let types::object::Property::Indexer(idx) = &inner.properties[0]
        {
            let id = idx.id.as_ref().expect("labeled indexer id");
            assert_eq!(id.loc.start.column, 12);
            assert_eq!(id.loc.end.column, 15);
            assert_eq!(idx.loc.end.column, 32);
        } else {
            panic!("expected labeled Indexer");
        }
        let computed_ty = parse_flow_type_alias("type S = { [(foo)]: number; };");
        if let types::TypeInner::Object { inner, .. } = computed_ty.deref()
            && let types::object::Property::NormalProperty(p) = &inner.properties[0]
            && let ast::expression::object::Key::Computed(ck) = &p.key
        {
            assert_eq!(ck.loc.start.column, 11);
            assert_eq!(ck.loc.end.column, 18);
            assert_eq!(p.loc.end.column, 26);
        } else {
            panic!("expected Computed property with [...] loc");
        }
        assert!(matches!(
            parse_flow_type_alias("type I<T, K> = T?.[K];").deref(),
            types::TypeInner::OptionalIndexedAccess { .. }
        ));
        assert!(matches!(
            parse_flow_type_alias("type Q = typeof Foo.bar;").deref(),
            types::TypeInner::Typeof { .. }
        ));
        match parse_flow_type_alias("type N = -42;").deref() {
            types::TypeInner::NumberLiteral { literal, .. } => {
                assert_eq!(literal.value, -42.0);
                assert_eq!(literal.raw.as_str(), "-42");
            }
            other => panic!("expected NumberLiteral, got {other:?}"),
        }
    }
}
