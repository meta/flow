/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Lowering of Flow `record` declarations and record expressions into stock
//! `oxc_ast`, mirroring `flow_parser::babel_adapter::record_lowering`.

use flow_oxc_ast::ast as flow_ast;
use flow_oxc_span::GetSpan;
use oxc_allocator::Box as ArenaBox;
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast as oxc;
use oxc_span::Span;
use oxc_str::JSStr;
use oxc_str::Str;
use oxc_syntax::operator::AssignmentOperator;

use crate::Lowerer;
use crate::LoweringError;
use crate::convert;

enum RecordKey<'b> {
    Ident(String),
    String(JSStr<'b>),
    Number(f64),
    BigInt(String),
}

impl<'a, 'b> Lowerer<'a, 'b> {
    /// Lower `Point { x: 1, y: 2 }` -> `new Point({ x: 1, y: 2 })`.
    pub fn lower_record_expression(
        &mut self,
        rec: &flow_ast::FlowRecordExpression<'_>,
    ) -> oxc::Expression<'b> {
        let span = convert::convert_span(rec.span);
        let callee = self.lower_expression(&rec.constructor);
        let obj = self.lower_object_expression(&rec.properties);
        let mut args = ArenaVec::with_capacity_in(1, self);
        args.push(oxc::Argument::ObjectExpression(ArenaBox::new_in(obj, self)));
        oxc::Expression::NewExpression(oxc::NewExpression::boxed(span, callee, None, args, self))
    }

    /// Lower `record Point { x: number = 0, y: number, dist() { ... } }` into
    /// `class Point { constructor({ x = 0, y }) { this.x = x; this.y = y; } dist() { ... } }`.
    pub fn lower_record_declaration(&mut self, c: &flow_ast::Class<'_>) -> oxc::Class<'b> {
        let construct_span = convert::convert_span(c.span);
        let id = c.id.as_ref().map(|id| {
            self.gen_id.add_usage(id.name.as_str());
            convert::convert_binding_identifier(id, self)
        });

        let mut ctor_props = ArenaVec::new_in(self);
        let mut ctor_assignments = ArenaVec::new_in(self);
        let mut other_elements = ArenaVec::new_in(self);

        for el in &c.body.body {
            match el {
                flow_ast::ClassElement::PropertyDefinition(p) if !p.r#static => {
                    if p.declare
                        || p.r#type
                            == flow_ast::PropertyDefinitionType::TSAbstractPropertyDefinition
                    {
                        continue;
                    }
                    let prop_span = convert::convert_span(p.span);
                    let Some(record_key) = self.record_property_key(&p.key) else {
                        self.record_error(LoweringError::syntax(
                            convert::convert_span(p.key.span()),
                            "Unsupported record property key.",
                        ));
                        continue;
                    };
                    let (param_name, shorthand) = match &record_key {
                        RecordKey::Ident(name) if !is_reserved(name) => {
                            self.gen_id.add_usage(name);
                            (name.clone(), true)
                        }
                        _ => (self.gen_id.fresh("record_prop"), false),
                    };

                    let lowered_key = self.lower_property_key(&p.key);
                    let binding_ident =
                        convert::make_binding_pattern_ident(prop_span, &param_name, self);
                    let prop_value = match &p.value {
                        Some(default_expr) => {
                            let right = self.lower_expression(default_expr);
                            oxc::BindingPattern::AssignmentPattern(oxc::AssignmentPattern::boxed(
                                prop_span,
                                binding_ident,
                                right,
                                self,
                            ))
                        }
                        None => binding_ident,
                    };
                    ctor_props.push(oxc::BindingProperty::new(
                        prop_span,
                        lowered_key,
                        prop_value,
                        shorthand,
                        self,
                    ));

                    // `this.<key> = <param_name>;`
                    let this_expr = oxc::Expression::ThisExpression(oxc::ThisExpression::boxed(
                        prop_span, self,
                    ));
                    let target = match record_key {
                        RecordKey::Ident(name) => oxc::AssignmentTarget::StaticMemberExpression(
                            oxc::StaticMemberExpression::boxed(
                                prop_span,
                                this_expr,
                                convert::make_identifier_name(prop_span, &name, self),
                                false,
                                self,
                            ),
                        ),
                        RecordKey::String(val) => oxc::AssignmentTarget::ComputedMemberExpression(
                            oxc::ComputedMemberExpression::boxed(
                                prop_span,
                                this_expr,
                                convert::make_js_string_literal_expr(val, self),
                                false,
                                self,
                            ),
                        ),
                        RecordKey::Number(val) => oxc::AssignmentTarget::ComputedMemberExpression(
                            oxc::ComputedMemberExpression::boxed(
                                prop_span,
                                this_expr,
                                oxc::Expression::NumericLiteral(oxc::NumericLiteral::boxed(
                                    Span::default(),
                                    val,
                                    None,
                                    self,
                                )),
                                false,
                                self,
                            ),
                        ),
                        RecordKey::BigInt(val) => oxc::AssignmentTarget::ComputedMemberExpression(
                            oxc::ComputedMemberExpression::boxed(
                                prop_span,
                                this_expr,
                                oxc::Expression::BigIntLiteral(oxc::BigIntLiteral::boxed(
                                    Span::default(),
                                    Str::from_str_in(&val, self),
                                    None,
                                    self,
                                )),
                                false,
                                self,
                            ),
                        ),
                    };
                    let rhs = convert::make_identifier_expr(prop_span, &param_name, self);
                    let assign =
                        oxc::Expression::AssignmentExpression(oxc::AssignmentExpression::boxed(
                            prop_span,
                            AssignmentOperator::Assign,
                            target,
                            rhs,
                            self,
                        ));
                    ctor_assignments.push(oxc::Statement::ExpressionStatement(
                        oxc::ExpressionStatement::boxed(prop_span, assign, self),
                    ));
                }
                other => {
                    if let Some(lowered) = self.lower_class_element_public(other) {
                        other_elements.push(lowered);
                    }
                }
            }
        }

        let mut ctor_param_items = ArenaVec::with_capacity_in(1, self);
        if !ctor_props.is_empty() {
            let obj_pat = oxc::BindingPattern::ObjectPattern(oxc::ObjectPattern::boxed(
                construct_span,
                ctor_props,
                None,
                self,
            ));
            ctor_param_items.push(oxc::FormalParameter::new(
                construct_span,
                ArenaVec::new_in(self),
                obj_pat,
                None,
                None,
                false,
                None,
                false,
                false,
                self,
            ));
        }

        let ctor_params = oxc::FormalParameters::boxed(
            construct_span,
            oxc::FormalParameterKind::FormalParameter,
            ctor_param_items,
            None,
            self,
        );
        let ctor_body = oxc::FunctionBody::boxed(
            construct_span,
            ArenaVec::new_in(self),
            ctor_assignments,
            self,
        );
        let ctor_fn = oxc::Function::boxed(
            construct_span,
            oxc::FunctionType::FunctionExpression,
            None,
            false,
            false,
            false,
            None,
            None,
            ctor_params,
            None,
            Some(ctor_body),
            self,
        );
        let ctor_key = oxc::PropertyKey::StaticIdentifier(ArenaBox::new_in(
            convert::make_identifier_name(construct_span, "constructor", self),
            self,
        ));
        let ctor_method = oxc::ClassElement::MethodDefinition(oxc::MethodDefinition::boxed(
            construct_span,
            oxc::MethodDefinitionType::MethodDefinition,
            ArenaVec::new_in(self),
            ctor_key,
            ctor_fn,
            oxc::MethodDefinitionKind::Constructor,
            false,
            false,
            false,
            None,
            self,
        ));

        let mut body_items = ArenaVec::with_capacity_in(1 + other_elements.len(), self);
        body_items.push(ctor_method);
        for el in other_elements {
            body_items.push(el);
        }

        let body = oxc::ClassBody::boxed(convert::convert_span(c.body.span), body_items, self);
        oxc::Class::new(
            construct_span,
            oxc::ClassType::ClassDeclaration,
            ArenaVec::new_in(self),
            id,
            None,
            None,
            ArenaVec::new_in(self),
            body,
            false,
            false,
            self,
        )
    }
    fn record_property_key(&self, key: &flow_ast::PropertyKey<'_>) -> Option<RecordKey<'b>> {
        match key {
            flow_ast::PropertyKey::StaticIdentifier(id) => {
                Some(RecordKey::Ident(id.name.as_str().to_owned()))
            }
            flow_ast::PropertyKey::StaticStringLiteral(s) => {
                Some(RecordKey::String(convert::convert_js_str(s.value, self)))
            }
            flow_ast::PropertyKey::StaticNumericLiteral(n) => Some(RecordKey::Number(n.value)),
            flow_ast::PropertyKey::StaticBigIntLiteral(b) => {
                Some(RecordKey::BigInt(b.value.as_str().to_owned()))
            }
            _ => None,
        }
    }
}

fn is_reserved(name: &str) -> bool {
    matches!(
        name,
        "arguments"
            | "await"
            | "break"
            | "case"
            | "catch"
            | "class"
            | "const"
            | "continue"
            | "debugger"
            | "default"
            | "delete"
            | "do"
            | "else"
            | "enum"
            | "eval"
            | "export"
            | "extends"
            | "false"
            | "finally"
            | "for"
            | "function"
            | "if"
            | "implements"
            | "import"
            | "in"
            | "instanceof"
            | "interface"
            | "let"
            | "new"
            | "null"
            | "package"
            | "private"
            | "protected"
            | "public"
            | "return"
            | "static"
            | "super"
            | "switch"
            | "this"
            | "throw"
            | "true"
            | "try"
            | "typeof"
            | "var"
            | "void"
            | "while"
            | "with"
            | "yield"
    )
}

#[cfg(test)]
mod tests {
    use flow_oxc_allocator::Allocator as FlowAllocator;
    use flow_oxc_parser::Parser as FlowParser;
    use flow_oxc_span::SourceType as FlowSourceType;
    use oxc_allocator::Allocator;
    use oxc_ast::ast as oxc;
    use oxc_semantic::SemanticBuilder;

    use crate::LoweringOptions;
    use crate::lower_program;

    #[test]
    fn lowers_record_declaration_and_expression() {
        let src = r#"
export class Point<T> {
    x: number = 0;
    y: number;
    'k-v': string = 'a';
    0x10: number = 1;
    1n: string = 'bi';
    static: boolean = false;
    let: number = 2;
    eval: string = 'e';
    arguments: number = 3;
    dist(): number { return this.x + this.y; }
    static origin: number = 0;
}

const p = ({ x: 1, y: 2, 'k-v': 'b' });
"#;
        let flow_alloc = FlowAllocator::new();
        let st = FlowSourceType::mjs().with_flow(true).with_jsx(true);
        let mut parsed = FlowParser::new(&flow_alloc, src, st).parse();
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);

        // Mark parsed class as a FlowRecordDeclaration and wrap object literal as FlowRecordExpression.
        if let flow_oxc_ast::ast::Statement::ExportDeclaration(ed) = &mut parsed.program.body[0]
            && let flow_oxc_ast::ast::Declaration::ClassDeclaration(cls) = &mut ed.declaration
        {
            cls.r#type = flow_oxc_ast::ast::ClassType::FlowRecordDeclaration;
        }
        if let flow_oxc_ast::ast::Statement::VariableDeclaration(vd) = &mut parsed.program.body[1]
            && let Some(init) = &mut vd.declarations[0].init
            && let flow_oxc_ast::ast::Expression::ParenthesizedExpression(paren) = init
        {
            let ast = flow_oxc_ast::builder::DummyAstBuilder::new(&flow_alloc);
            let flow_span = paren.span;
            let obj = match &mut paren.expression {
                flow_oxc_ast::ast::Expression::ObjectExpression(o) => {
                    let placeholder = flow_oxc_ast::ast::ObjectExpression::boxed(
                        flow_span,
                        flow_oxc_allocator::Vec::new_in(&ast),
                        &ast,
                    );
                    std::mem::replace(o, placeholder)
                }
                other => panic!("expected ObjectExpression, got {other:?}"),
            };
            let ctor = flow_oxc_ast::ast::Expression::Identifier(
                flow_oxc_ast::ast::IdentifierReference::boxed(
                    flow_span,
                    flow_oxc_str::Ident::from_str_in("Point", &ast),
                    &ast,
                ),
            );
            *init = flow_oxc_ast::ast::Expression::FlowRecordExpression(
                flow_oxc_ast::ast::FlowRecordExpression::boxed(flow_span, ctor, None, obj, &ast),
            );
        }

        let alloc = Allocator::new();
        let lowered = lower_program(&alloc, &parsed.program, &LoweringOptions::default())
            .expect("lowering succeeds");
        assert_eq!(lowered.program.body.len(), 2);

        match &lowered.program.body[0] {
            oxc::Statement::ExportDeclaration(ed) => match &ed.declaration {
                oxc::Declaration::ClassDeclaration(cls) => {
                    assert_eq!(cls.id.as_ref().expect("id").name, "Point");
                    // constructor + dist() + static origin
                    assert_eq!(cls.body.body.len(), 3);
                    match &cls.body.body[0] {
                        oxc::ClassElement::MethodDefinition(m) => {
                            assert_eq!(m.kind, oxc::MethodDefinitionKind::Constructor);
                            assert_eq!(m.value.params.items.len(), 1);
                            assert_eq!(m.value.body.as_ref().expect("body").statements.len(), 9);
                        }
                        other => panic!("expected constructor, got {other:?}"),
                    }
                }
                other => panic!("expected ClassDeclaration, got {other:?}"),
            },
            other => panic!("expected ExportDeclaration, got {other:?}"),
        }

        match &lowered.program.body[1] {
            oxc::Statement::VariableDeclaration(vd) => {
                assert!(matches!(
                    vd.declarations[0].init.as_ref(),
                    Some(oxc::Expression::NewExpression(ne))
                        if ne.arguments.len() == 1
                ));
            }
            other => panic!("expected const p = new Point(...), got {other:?}"),
        }

        let sem = SemanticBuilder::new().build(&lowered.program);
        assert!(
            sem.diagnostics.is_empty(),
            "semantic errors: {:?}",
            sem.diagnostics
        );
    }
}
