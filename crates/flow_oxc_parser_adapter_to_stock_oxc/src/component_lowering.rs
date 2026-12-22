/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Lowering of Flow `component` declarations into stock `oxc_ast`, mirroring
//! `flow_parser::babel_adapter::component_lowering`.

use flow_oxc_ast::ast as flow_ast;
use flow_oxc_span::GetSpan;
use oxc_allocator::Box as ArenaBox;
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast as oxc;
use oxc_span::Span;

use crate::Lowerer;
use crate::LoweringError;
use crate::ReactRuntimeTarget;
use crate::convert;

struct LoweredComponent<'b> {
    function: oxc::Function<'b>,
    wrapper: Option<oxc::VariableDeclaration<'b>>,
    exported_id: oxc::IdentifierReference<'b>,
}

impl<'a, 'b> Lowerer<'a, 'b> {
    pub fn lower_component_statement_into(
        &mut self,
        comp: &flow_ast::FlowComponentDeclaration<'_>,
        out: &mut ArenaVec<'b, oxc::Statement<'b>>,
    ) {
        if comp.declare || comp.body.is_none() {
            return;
        }
        let Some(lowered) = self.lower_component(comp) else {
            return;
        };
        out.push(oxc::Statement::FunctionDeclaration(ArenaBox::new_in(
            lowered.function,
            self,
        )));
        if let Some(wrapper) = lowered.wrapper {
            insert_hoisted_wrapper(
                out,
                oxc::Statement::VariableDeclaration(ArenaBox::new_in(wrapper, self)),
            );
        }
    }

    pub fn lower_export_component_into(
        &mut self,
        export_span: Span,
        comp: &flow_ast::FlowComponentDeclaration<'_>,
        out: &mut ArenaVec<'b, oxc::Statement<'b>>,
    ) {
        if comp.declare || comp.body.is_none() {
            return;
        }
        let Some(lowered) = self.lower_component(comp) else {
            return;
        };
        match lowered.wrapper {
            None => {
                let decl =
                    oxc::Declaration::FunctionDeclaration(ArenaBox::new_in(lowered.function, self));
                out.push(oxc::Statement::ExportDeclaration(
                    oxc::ExportDeclaration::boxed(export_span, decl, self),
                ));
            }
            Some(wrapper) => {
                let id_span = convert::convert_span(comp.id.span);
                let name = comp.id.name.as_str();
                out.push(oxc::Statement::FunctionDeclaration(ArenaBox::new_in(
                    lowered.function,
                    self,
                )));
                insert_hoisted_wrapper(
                    out,
                    oxc::Statement::VariableDeclaration(ArenaBox::new_in(wrapper, self)),
                );
                let mut specs = ArenaVec::with_capacity_in(1, self);
                specs.push(oxc::ExportSpecifier::new(
                    id_span,
                    oxc::ModuleExportName::IdentifierReference(convert::make_identifier_reference(
                        id_span, name, self,
                    )),
                    oxc::ModuleExportName::IdentifierName(convert::make_identifier_name(
                        id_span, name, self,
                    )),
                    oxc::ImportOrExportKind::Value,
                    self,
                ));
                out.push(oxc::Statement::ExportNamedDeclaration(
                    oxc::ExportNamedDeclaration::boxed(
                        export_span,
                        specs,
                        oxc::ImportOrExportKind::Value,
                        self,
                    ),
                ));
            }
        }
    }

    pub fn lower_export_default_component_into(
        &mut self,
        export_span: Span,
        comp: &flow_ast::FlowComponentDeclaration<'_>,
        out: &mut ArenaVec<'b, oxc::Statement<'b>>,
    ) {
        if comp.declare || comp.body.is_none() {
            return;
        }
        let Some(lowered) = self.lower_component(comp) else {
            return;
        };
        match lowered.wrapper {
            None => {
                let decl = oxc::ExportDefaultDeclarationKind::FunctionDeclaration(
                    ArenaBox::new_in(lowered.function, self),
                );
                out.push(oxc::Statement::ExportDefaultDeclaration(
                    oxc::ExportDefaultDeclaration::boxed(export_span, decl, self),
                ));
            }
            Some(wrapper) => {
                out.push(oxc::Statement::FunctionDeclaration(ArenaBox::new_in(
                    lowered.function,
                    self,
                )));
                insert_hoisted_wrapper(
                    out,
                    oxc::Statement::VariableDeclaration(ArenaBox::new_in(wrapper, self)),
                );
                let id = oxc::ExportDefaultDeclarationKind::Identifier(ArenaBox::new_in(
                    lowered.exported_id,
                    self,
                ));
                out.push(oxc::Statement::ExportDefaultDeclaration(
                    oxc::ExportDefaultDeclaration::boxed(export_span, id, self),
                ));
            }
        }
    }

    fn lower_component(
        &mut self,
        comp: &flow_ast::FlowComponentDeclaration<'_>,
    ) -> Option<LoweredComponent<'b>> {
        let body = comp.body.as_deref()?;
        let comp_span = convert::convert_span(comp.span);
        let id_span = convert::convert_span(comp.id.span);
        let comp_name = comp.id.name.as_str();
        self.gen_id.add_usage(comp_name);

        let (formal_params, has_ref_wrapper) = self.lower_component_params(&comp.params)?;
        let lowered_body = self.lower_function_body(body);

        let internal_id = if has_ref_wrapper {
            let internal_name = format!("{comp_name}_withRef");
            self.gen_id.add_usage(&internal_name);
            convert::make_binding_identifier(id_span, &internal_name, self)
        } else {
            convert::convert_binding_identifier(&comp.id, self)
        };

        let function = oxc::Function::new(
            comp_span,
            oxc::FunctionType::FunctionDeclaration,
            Some(internal_id),
            false,
            comp.r#async,
            false,
            None,
            None,
            ArenaBox::new_in(formal_params, self),
            None,
            Some(ArenaBox::new_in(lowered_body, self)),
            self,
        );
        self.metadata.component_functions.insert(comp_span);

        let wrapper = has_ref_wrapper.then(|| {
            let internal_name = format!("{comp_name}_withRef");
            let react = convert::make_identifier_expr(comp_span, "React", self);
            let callee = convert::make_static_member_expr(comp_span, react, "forwardRef", self);
            let mut args = ArenaVec::with_capacity_in(1, self);
            args.push(oxc::Argument::from(convert::make_identifier_expr(
                id_span,
                &internal_name,
                self,
            )));
            let call = convert::make_call_expr(comp_span, callee, args, self);
            let binding = oxc::BindingPattern::BindingIdentifier(ArenaBox::new_in(
                convert::convert_binding_identifier(&comp.id, self),
                self,
            ));
            self.make_const_decl(comp_span, binding, call)
        });

        let exported_id = convert::make_identifier_reference(id_span, comp_name, self);

        Some(LoweredComponent {
            function,
            wrapper,
            exported_id,
        })
    }

    fn lower_component_params(
        &mut self,
        params: &flow_ast::FlowComponentParameters<'_>,
    ) -> Option<(oxc::FormalParameters<'b>, bool)> {
        let params_span = convert::convert_span(params.span);
        if params.items.is_empty() && params.rest.is_none() {
            return Some((
                oxc::FormalParameters::new(
                    params_span,
                    oxc::FormalParameterKind::FormalParameter,
                    ArenaVec::new_in(self),
                    None,
                    self,
                ),
                false,
            ));
        }

        let extract_ref = self.options.react_runtime_target == ReactRuntimeTarget::React18;
        let mut ref_param: Option<&flow_ast::FlowComponentParameter<'_>> = None;
        let mut properties = ArenaVec::with_capacity_in(params.items.len(), self);

        for param in &params.items {
            if extract_ref && component_param_is_ref(&param.name) {
                ref_param = Some(param);
                continue;
            }
            let prop_span = convert::convert_span(param.span);
            let key = match &param.name {
                flow_ast::FlowComponentParameterName::Identifier(id) => {
                    oxc::PropertyKey::StaticIdentifier(ArenaBox::new_in(
                        convert::convert_identifier_name(id, self),
                        self,
                    ))
                }
                flow_ast::FlowComponentParameterName::StringLiteral(s) => {
                    oxc::PropertyKey::StaticStringLiteral(ArenaBox::new_in(
                        convert::convert_string_literal(s, self),
                        self,
                    ))
                }
            };
            let local = self.lower_binding_pattern(&param.local);
            let value = match &param.initializer {
                Some(init) => {
                    let right = self.lower_expression(init);
                    oxc::BindingPattern::AssignmentPattern(oxc::AssignmentPattern::boxed(
                        prop_span, local, right, self,
                    ))
                }
                None => local,
            };
            let shorthand = param.shorthand
                && matches!(
                    param.name,
                    flow_ast::FlowComponentParameterName::Identifier(_)
                );
            properties.push(oxc::BindingProperty::new(
                prop_span, key, value, shorthand, self,
            ));
        }

        let mut rest_only_ident: Option<oxc::BindingPattern<'b>> = None;
        let mut rest_el: Option<ArenaBox<'b, oxc::BindingRestElement<'b>>> = None;
        if let Some(rest) = params.rest.as_deref() {
            let rest_span = convert::convert_span(rest.span);
            match &rest.argument {
                flow_ast::BindingPattern::BindingIdentifier(id) => {
                    self.gen_id.add_usage(id.name.as_str());
                    let arg = oxc::BindingPattern::BindingIdentifier(ArenaBox::new_in(
                        convert::convert_binding_identifier(id, self),
                        self,
                    ));
                    if properties.is_empty() {
                        rest_only_ident = Some(arg);
                    } else {
                        rest_el = Some(oxc::BindingRestElement::boxed(rest_span, arg, self));
                    }
                }
                flow_ast::BindingPattern::ObjectPattern(_) => {
                    if let oxc::BindingPattern::ObjectPattern(lowered_obj) =
                        self.lower_binding_pattern(&rest.argument)
                    {
                        let inner = lowered_obj.unbox();
                        for p in inner.properties {
                            properties.push(p);
                        }
                        rest_el = inner.rest;
                    }
                }
                other => {
                    self.record_error(LoweringError::syntax(
                        convert::convert_span(other.span()),
                        "Invalid component rest parameter pattern.",
                    ));
                    return None;
                }
            }
        }

        let mut formal_items = ArenaVec::with_capacity_in(2, self);

        if let Some(props_ident) = rest_only_ident {
            formal_items.push(oxc::FormalParameter::new(
                params_span,
                ArenaVec::new_in(self),
                props_ident,
                None,
                None,
                false,
                None,
                false,
                false,
                self,
            ));
        } else if properties.is_empty() && rest_el.is_none() {
            if let Some(rp) = ref_param {
                let empty_span = Span::new(rp.span.start, rp.span.start);
                let placeholder = convert::make_binding_pattern_ident(
                    empty_span,
                    "_$$empty_props_placeholder$$",
                    self,
                );
                formal_items.push(oxc::FormalParameter::new(
                    empty_span,
                    ArenaVec::new_in(self),
                    placeholder,
                    None,
                    None,
                    false,
                    None,
                    false,
                    false,
                    self,
                ));
            }
        } else {
            let obj_pat = oxc::BindingPattern::ObjectPattern(oxc::ObjectPattern::boxed(
                params_span,
                properties,
                rest_el,
                self,
            ));
            formal_items.push(oxc::FormalParameter::new(
                params_span,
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

        let has_ref_wrapper = if let Some(rp) = ref_param {
            let rp_span = convert::convert_span(rp.span);
            let local = self.lower_binding_pattern(&rp.local);
            let initializer = rp
                .initializer
                .as_ref()
                .map(|init| ArenaBox::new_in(self.lower_expression(init), self));
            formal_items.push(oxc::FormalParameter::new(
                rp_span,
                ArenaVec::new_in(self),
                local,
                None,
                initializer,
                false,
                None,
                false,
                false,
                self,
            ));
            true
        } else {
            false
        };

        Some((
            oxc::FormalParameters::new(
                params_span,
                oxc::FormalParameterKind::FormalParameter,
                formal_items,
                None,
                self,
            ),
            has_ref_wrapper,
        ))
    }
}

/// Insert a synthesized `const Foo = React.forwardRef(Foo_withRef);` wrapper
/// right after leading imports (before any runtime statements that might
/// reference `Foo`, since Flow `component` declarations hoist like functions
/// and `function Foo_withRef` is already hoisted by JavaScript).
fn insert_hoisted_wrapper<'b>(
    out: &mut ArenaVec<'b, oxc::Statement<'b>>,
    wrapper: oxc::Statement<'b>,
) {
    let pos = out
        .iter()
        .position(|s| !matches!(s, oxc::Statement::ImportDeclaration(_)))
        .unwrap_or(out.len());
    out.insert(pos, wrapper);
}

fn component_param_is_ref(name: &flow_ast::FlowComponentParameterName<'_>) -> bool {
    match name {
        flow_ast::FlowComponentParameterName::Identifier(id) => id.name == "ref",
        flow_ast::FlowComponentParameterName::StringLiteral(s) => s.value == "ref",
    }
}

#[cfg(test)]
mod tests {
    use flow_oxc_allocator::Allocator as FlowAllocator;
    use flow_oxc_parser::Parser as FlowParser;
    use flow_oxc_span::SourceType as FlowSourceType;
    use oxc_allocator::Allocator;
    use oxc_ast::ast as oxc;
    use oxc_semantic::SemanticBuilder;

    use crate::COMPONENT_FUNCTION_FLAG;
    use crate::LoweringOptions;
    use crate::ReactRuntimeTarget;
    use crate::lower_program;

    fn lower<'b>(
        alloc: &'b Allocator,
        src: &str,
        options: &LoweringOptions,
    ) -> crate::LoweredProgram<'b> {
        let flow_alloc = FlowAllocator::new();
        let st = FlowSourceType::mjs().with_flow(true).with_jsx(true);
        let parsed = FlowParser::new(&flow_alloc, src, st).parse();
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let lowered = lower_program(alloc, &parsed.program, options).expect("lowering succeeds");
        let sem = SemanticBuilder::new().build(&lowered.program);
        assert!(
            sem.diagnostics.is_empty(),
            "semantic errors: {:?}",
            sem.diagnostics
        );
        lowered
    }

    #[test]
    fn lowers_component_react18_with_ref_forwardref_and_exports() {
        let src = r#"
const Memo = React.memo(RefOnly);

component Button(label: string, 'data-id' as dataId?: string = 'x', ref: any = null, ...rest: { ... }) {
    return <button ref={ref} data-id={dataId} {...rest}>{label}</button>;
}

export component Empty() {
    return null;
}

export component Wrapper(...props: { ... }) {
    return <div {...props} />;
}

export default component RefOnly(ref: any) {
    return <div ref={ref} />;
}
"#;
        let alloc = Allocator::new();
        let lowered = lower(&alloc, src, &LoweringOptions::default());
        // Both React.forwardRef const wrappers are hoisted before `const Memo = React.memo(RefOnly);`
        assert!(matches!(
            lowered.program.body[0],
            oxc::Statement::VariableDeclaration(_)
        ));
        assert!(matches!(
            lowered.program.body[1],
            oxc::Statement::VariableDeclaration(_)
        ));
        // `Button_withRef` has `ref` default on `FormalParameter::initializer`
        let button_fn = lowered
            .program
            .body
            .iter()
            .find_map(|s| match s {
                oxc::Statement::FunctionDeclaration(f)
                    if f.id.as_ref().is_some_and(|id| id.name == "Button_withRef") =>
                {
                    Some(f)
                }
                _ => None,
            })
            .expect("Button_withRef fn");
        assert_eq!(button_fn.params.items.len(), 2);
        assert!(button_fn.params.items[1].initializer.is_some());
        assert_eq!(
            lowered.metadata.flags_for_span(button_fn.span) & COMPONENT_FUNCTION_FLAG,
            COMPONENT_FUNCTION_FLAG
        );

        // Rest-only `Wrapper(...props)` lowers directly to `function Wrapper(props)` (not `{ ...props }`)
        let wrapper_fn = lowered
            .program
            .body
            .iter()
            .find_map(|s| match s {
                oxc::Statement::ExportDeclaration(ed) => match &ed.declaration {
                    oxc::Declaration::FunctionDeclaration(f)
                        if f.id.as_ref().is_some_and(|id| id.name == "Wrapper") =>
                    {
                        Some(f)
                    }
                    _ => None,
                },
                _ => None,
            })
            .expect("Wrapper fn");
        assert_eq!(wrapper_fn.params.items.len(), 1);
        assert!(matches!(
            wrapper_fn.params.items[0].pattern,
            oxc::BindingPattern::BindingIdentifier(_)
        ));

        assert!(matches!(
            lowered.program.body.last(),
            Some(oxc::Statement::ExportDefaultDeclaration(_))
        ));
    }

    #[test]
    fn lowers_component_react19_keeps_ref_in_props() {
        let src = r#"
export component Input(value: string, ref: any) {
    return <input value={value} ref={ref} />;
}
"#;
        let alloc = Allocator::new();
        let opts = LoweringOptions {
            react_runtime_target: ReactRuntimeTarget::React19,
            ..LoweringOptions::default()
        };
        let lowered = lower(&alloc, src, &opts);
        assert_eq!(lowered.program.body.len(), 1);
        match &lowered.program.body[0] {
            oxc::Statement::ExportDeclaration(ed) => match &ed.declaration {
                oxc::Declaration::FunctionDeclaration(f) => {
                    assert_eq!(f.id.as_ref().expect("id").name, "Input");
                    assert_eq!(f.params.items.len(), 1);
                }
                other => panic!("expected FunctionDeclaration, got {other:?}"),
            },
            other => panic!("expected ExportDeclaration, got {other:?}"),
        }
    }
}
