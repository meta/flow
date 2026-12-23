/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Rust lowering of Flow `component` and `hook` declarations directly on `flow_oxc_ast`.
//!
//! Mirrors `crates/flow_parser/src/babel_adapter/component_lowering.rs`:
//! - Lowers `FlowComponentDeclaration` (standalone, `export`, `export default`) to
//!   `FunctionDeclaration` with `$ReadOnly<{ ... }>` props type and `React.Node` return type.
//! - Under React 18, extracts `ref` as the 2nd param, renames the function `{Name}_withRef`,
//!   and hoists `const Name = React.forwardRef(Name_withRef)` before the first statement
//!   referencing `Name`.
//! - Lowers `FunctionType::FlowHookDeclaration` to `FunctionType::FunctionDeclaration`.
//! - Records lowered component/hook function spans in `BabelLoweringMetadata` so the Babel
//!   adapter can attach `__componentDeclaration` / `__hookDeclaration` in O(1).

use flow_oxc_allocator::Allocator;
use flow_oxc_allocator::ArenaBox;
use flow_oxc_allocator::ArenaVec;
use flow_oxc_allocator::TakeIn;
use flow_oxc_ast::ast::*;
use flow_oxc_ast::builder::AstBuilder;
use flow_oxc_span::GetSpan;
use flow_oxc_span::Span;
use flow_oxc_str::Ident;

use super::BabelLoweringError;
use super::BabelLoweringMetadata;
use super::ReactRuntimeTarget;
use super::visit::MutVisitor;
use super::visit::walk_expression;
use super::visit::walk_function;
use super::visit::walk_statement;

struct NameFinder<'a> {
    target: &'a str,
    found: bool,
}

impl<'a> MutVisitor<'a> for NameFinder<'_> {
    fn visit_expression(&mut self, expr: &mut Expression<'a>) {
        if self.found {
            return;
        }
        if let Expression::Identifier(id) = expr
            && id.name.as_str() == self.target
        {
            self.found = true;
            return;
        }
        if let Expression::UpdateExpression(u) = expr
            && let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = &u.argument
            && id.name.as_str() == self.target
        {
            self.found = true;
            return;
        }
        walk_expression(self, expr);
    }

    fn visit_binding_pattern(&mut self, pat: &mut BindingPattern<'a>) {
        if self.found {
            return;
        }
        if let BindingPattern::BindingIdentifier(id) = pat
            && id.name.as_str() == self.target
        {
            self.found = true;
            return;
        }
        super::visit::walk_binding_pattern(self, pat);
    }

    fn visit_assignment_target(&mut self, target: &mut AssignmentTarget<'a>) {
        if self.found {
            return;
        }
        match target {
            AssignmentTarget::AssignmentTargetIdentifier(id) => {
                if id.name.as_str() == self.target {
                    self.found = true;
                    return;
                }
            }
            AssignmentTarget::ObjectAssignmentTarget(obj) => {
                for prop in obj.properties.iter() {
                    if let AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(p) = prop
                        && p.binding.name.as_str() == self.target
                    {
                        self.found = true;
                        return;
                    }
                }
            }
            _ => {}
        }
        super::visit::walk_assignment_target(self, target);
    }

    fn visit_jsx_element_name(&mut self, name: &mut JSXElementName<'a>) {
        if self.found {
            return;
        }
        match name {
            JSXElementName::Identifier(id) => {
                if id.name.as_str() == self.target {
                    self.found = true;
                }
            }
            JSXElementName::IdentifierReference(id) => {
                if id.name.as_str() == self.target {
                    self.found = true;
                }
            }
            JSXElementName::MemberExpression(mem) => {
                let mut obj = &mem.object;
                loop {
                    match obj {
                        JSXMemberExpressionObject::IdentifierReference(id) => {
                            if id.name.as_str() == self.target {
                                self.found = true;
                            }
                            break;
                        }
                        JSXMemberExpressionObject::MemberExpression(inner) => obj = &inner.object,
                        JSXMemberExpressionObject::ThisExpression(_) => break,
                    }
                }
            }
            JSXElementName::NamespacedName(_) | JSXElementName::ThisExpression(_) => {}
        }
    }

    fn visit_statement(&mut self, stmt: &mut Statement<'a>) {
        if self.found {
            return;
        }
        if let Statement::ExportNamedDeclaration(exp) = stmt {
            for spec in exp.specifiers.iter() {
                match &spec.local {
                    ModuleExportName::IdentifierReference(id)
                        if id.name.as_str() == self.target =>
                    {
                        self.found = true;
                        return;
                    }
                    ModuleExportName::IdentifierName(id) if id.name.as_str() == self.target => {
                        self.found = true;
                        return;
                    }
                    _ => {}
                }
            }
        }
        walk_statement(self, stmt);
    }
}

fn statement_references_name<'a>(stmt: &mut Statement<'a>, name: &str) -> bool {
    let mut finder = NameFinder {
        target: name,
        found: false,
    };
    finder.visit_statement(stmt);
    finder.found
}

enum ExportWrapper {
    None,
    Named(Span),
    Default(Span),
}

struct ComponentLowerer<'a> {
    ast: AstBuilder<'a>,
    target: ReactRuntimeTarget,
    error: Option<BabelLoweringError>,
    metadata: BabelLoweringMetadata,
}

impl<'a> ComponentLowerer<'a> {
    fn fail<T>(&mut self, span: Span, msg: impl Into<String>) -> Option<T> {
        if self.error.is_none() {
            self.error = Some(BabelLoweringError::syntax(span, msg));
        }
        None
    }

    fn param_name_str<'b>(name: &'b FlowComponentParameterName<'a>) -> &'b str {
        match name {
            FlowComponentParameterName::Identifier(id) => id.name.as_str(),
            FlowComponentParameterName::StringLiteral(lit) => lit.value.as_str().unwrap_or(""),
        }
    }

    fn prop_key_from_param_name(&self, name: FlowComponentParameterName<'a>) -> PropertyKey<'a> {
        match name {
            FlowComponentParameterName::Identifier(id) => PropertyKey::StaticIdentifier(id),
            FlowComponentParameterName::StringLiteral(lit) => PropertyKey::StaticStringLiteral(lit),
        }
    }

    fn clone_prop_key_from_param_name(
        &self,
        name: &FlowComponentParameterName<'a>,
    ) -> PropertyKey<'a> {
        match name {
            FlowComponentParameterName::Identifier(id) => {
                PropertyKey::StaticIdentifier(IdentifierName::boxed(id.span, id.name, &self.ast))
            }
            FlowComponentParameterName::StringLiteral(lit) => PropertyKey::StaticStringLiteral(
                StringLiteral::boxed(lit.span, lit.value, lit.raw, &self.ast),
            ),
        }
    }

    fn make_declare_const_any(
        &self,
        span: Span,
        id: BindingIdentifier<'a>,
    ) -> VariableDeclaration<'a> {
        let any_ty = TSType::TSAnyKeyword(TSAnyKeyword::boxed(span, &self.ast));
        let annot = TSTypeAnnotation::boxed(span, any_ty, &self.ast);
        let pat = BindingPattern::BindingIdentifier(ArenaBox::new_in(id, &self.ast));
        let decl = VariableDeclarator::new(span, pat, Some(annot), None, false, &self.ast);
        let decls = ArenaVec::from_array_in([decl], &self.ast);
        VariableDeclaration::new(span, VariableDeclarationKind::Const, decls, true, &self.ast)
    }

    fn make_react_node_return_type(&self, body_span: Span) -> ArenaBox<'a, TSTypeAnnotation<'a>> {
        let end_span = Span::new(body_span.end, body_span.end);
        let react = TSTypeName::IdentifierReference(IdentifierReference::boxed(
            end_span,
            Ident::from("React"),
            &self.ast,
        ));
        let node = IdentifierName::new(end_span, Ident::from("Node"), &self.ast);
        let qual =
            TSTypeName::QualifiedName(TSQualifiedName::boxed(end_span, react, node, &self.ast));
        let ty = TSType::TSTypeReference(TSTypeReference::boxed(end_span, qual, None, &self.ast));
        TSTypeAnnotation::boxed(end_span, ty, &self.ast)
    }

    fn build_props_readonly_type(
        &self,
        span: Span,
        prop_types: Vec<TSSignature<'a>>,
        rest_type: Option<TSType<'a>>,
    ) -> ArenaBox<'a, TSTypeAnnotation<'a>> {
        let mut members = ArenaVec::with_capacity_in(
            prop_types.len() + usize::from(rest_type.is_some()),
            &self.ast,
        );
        if let Some(rest_ty) = rest_type {
            members.push(TSSignature::FlowObjectTypeSpreadProperty(
                FlowObjectTypeSpreadProperty::boxed(span, rest_ty, &self.ast),
            ));
        }
        for pt in prop_types {
            members.push(pt);
        }
        let obj_ty = TSType::FlowObjectType(FlowObjectType::boxed(
            span, false, false, members, &self.ast,
        ));
        let targs = TSTypeParameterInstantiation::boxed(
            span,
            ArenaVec::from_array_in([obj_ty], &self.ast),
            &self.ast,
        );
        let readonly_name = TSTypeName::IdentifierReference(IdentifierReference::boxed(
            span,
            Ident::from("$ReadOnly"),
            &self.ast,
        ));
        let readonly_ref = TSType::TSTypeReference(TSTypeReference::boxed(
            span,
            readonly_name,
            Some(targs),
            &self.ast,
        ));
        TSTypeAnnotation::boxed(span, readonly_ref, &self.ast)
    }

    fn lower_component_into(
        &mut self,
        comp: &mut FlowComponentDeclaration<'a>,
        export: ExportWrapper,
        out: &mut ArenaVec<'a, Statement<'a>>,
    ) {
        let span = comp.span;

        if comp.declare || comp.body.is_none() {
            let id = comp.id.take_in(&self.ast);
            let var_decl = self.make_declare_const_any(span, id);
            match export {
                ExportWrapper::None => {
                    out.push(Statement::VariableDeclaration(ArenaBox::new_in(
                        var_decl, &self.ast,
                    )));
                }
                ExportWrapper::Named(exp_span) => {
                    out.push(Statement::ExportDeclaration(ExportDeclaration::boxed(
                        exp_span,
                        Declaration::VariableDeclaration(ArenaBox::new_in(var_decl, &self.ast)),
                        &self.ast,
                    )));
                }
                ExportWrapper::Default(_exp_span) => {
                    out.push(Statement::VariableDeclaration(ArenaBox::new_in(
                        var_decl, &self.ast,
                    )));
                }
            }
            return;
        }

        let params_span = comp.params.span;
        let mut items = comp.params.items.take_in(&self.ast);
        let mut rest_opt = comp.params.rest.take();

        // Lower nested components/hooks inside parameter initializers & destructuring defaults.
        for param in items.iter_mut() {
            self.visit_binding_pattern(&mut param.local);
            if let Some(init) = &mut param.initializer {
                self.visit_expression(init);
            }
        }
        if let Some(rest) = &mut rest_opt {
            self.visit_binding_pattern(&mut rest.argument);
        }

        let mut fn_param_items = ArenaVec::new_in(&self.ast);
        let mut ref_param: Option<FlowComponentParameter<'a>> = None;

        let is_direct_ident_rest = items.is_empty()
            && rest_opt
                .as_ref()
                .is_some_and(|r| matches!(r.argument, BindingPattern::BindingIdentifier(_)));
        if is_direct_ident_rest {
            let rest = rest_opt.expect("checked is_some_and").unbox();
            let fp = FormalParameter::new(
                rest.span,
                ArenaVec::new_in(&self.ast),
                rest.argument,
                rest.type_annotation,
                None,
                false,
                None,
                false,
                false,
                &self.ast,
            );
            fn_param_items.push(fp);
        } else {
            let mut obj_props = ArenaVec::new_in(&self.ast);
            let mut obj_rest: Option<ArenaBox<'a, BindingRestElement<'a>>> = None;
            let mut prop_types: Vec<TSSignature<'a>> = Vec::new();
            let mut rest_type: Option<TSType<'a>> = None;
            let mut rest_annot_direct: Option<ArenaBox<'a, TSTypeAnnotation<'a>>> = None;
            let mut rest_span_for_empty: Option<Span> = None;

            for param in items {
                let p_span = param.span;
                if self.target == ReactRuntimeTarget::React18
                    && Self::param_name_str(&param.name) == "ref"
                    && ref_param.is_none()
                {
                    ref_param = Some(param);
                    continue;
                }

                let type_key = self.clone_prop_key_from_param_name(&param.name);
                let prop_key = self.prop_key_from_param_name(param.name);
                let prop_value = if let Some(init) = param.initializer {
                    BindingPattern::AssignmentPattern(AssignmentPattern::boxed(
                        p_span,
                        param.local,
                        init,
                        &self.ast,
                    ))
                } else {
                    param.local
                };
                let is_optional =
                    param.optional || matches!(prop_value, BindingPattern::AssignmentPattern(_));
                obj_props.push(BindingProperty::new(
                    p_span,
                    prop_key,
                    prop_value,
                    param.shorthand,
                    &self.ast,
                ));

                let ty = match param.type_annotation {
                    Some(annot) => annot.unbox().type_annotation,
                    None => TSType::TSAnyKeyword(TSAnyKeyword::boxed(p_span, &self.ast)),
                };
                prop_types.push(TSSignature::FlowObjectTypeProperty(
                    FlowObjectTypeProperty::boxed(
                        p_span,
                        type_key,
                        false,
                        Some(ty),
                        FlowObjectTypePropertyKind::Init,
                        is_optional,
                        false,
                        false,
                        false,
                        false,
                        false,
                        false,
                        false,
                        None,
                        &self.ast,
                    ),
                ));
            }

            let no_named_props = prop_types.is_empty();
            if let Some(rest_box) = rest_opt {
                let rest = rest_box.unbox();
                let r_span = rest.span;
                let rest_annot = rest.type_annotation;
                rest_span_for_empty = Some(r_span);
                match rest.argument {
                    BindingPattern::ObjectPattern(obj_pat) => {
                        let inner = obj_pat.unbox();
                        for p in inner.properties {
                            obj_props.push(p);
                        }
                        if inner.rest.is_some() {
                            obj_rest = inner.rest;
                        }
                        if no_named_props {
                            rest_annot_direct = Some(rest_annot.unwrap_or_else(|| {
                                let any_ty =
                                    TSType::TSAnyKeyword(TSAnyKeyword::boxed(r_span, &self.ast));
                                TSTypeAnnotation::boxed(r_span, any_ty, &self.ast)
                            }));
                        } else {
                            rest_type = Some(match rest_annot {
                                Some(a) => a.unbox().type_annotation,
                                None => {
                                    TSType::TSAnyKeyword(TSAnyKeyword::boxed(r_span, &self.ast))
                                }
                            });
                        }
                    }
                    BindingPattern::BindingIdentifier(_) => {
                        obj_rest =
                            Some(BindingRestElement::boxed(r_span, rest.argument, &self.ast));
                        if no_named_props {
                            rest_annot_direct = Some(rest_annot.unwrap_or_else(|| {
                                let any_ty =
                                    TSType::TSAnyKeyword(TSAnyKeyword::boxed(r_span, &self.ast));
                                TSTypeAnnotation::boxed(r_span, any_ty, &self.ast)
                            }));
                        } else {
                            rest_type = Some(match rest_annot {
                                Some(a) => a.unbox().type_annotation,
                                None => {
                                    TSType::TSAnyKeyword(TSAnyKeyword::boxed(r_span, &self.ast))
                                }
                            });
                        }
                    }
                    other => {
                        self.fail::<()>(other.span(), "Invalid component rest parameter pattern.");
                        return;
                    }
                }
            }

            let has_props_obj = !obj_props.is_empty() || obj_rest.is_some();
            if has_props_obj {
                let first_span = obj_props
                    .first()
                    .map(GetSpan::span)
                    .or_else(|| obj_rest.as_deref().map(GetSpan::span))
                    .unwrap_or(params_span);
                let last_span = obj_rest
                    .as_deref()
                    .map(GetSpan::span)
                    .or_else(|| obj_props.last().map(GetSpan::span))
                    .unwrap_or(params_span);
                let pat_span = Span::new(first_span.start, last_span.end);
                let annot = rest_annot_direct.unwrap_or_else(|| {
                    self.build_props_readonly_type(params_span, prop_types, rest_type)
                });
                let obj_pat = BindingPattern::ObjectPattern(ObjectPattern::boxed(
                    pat_span, obj_props, obj_rest, &self.ast,
                ));
                fn_param_items.push(FormalParameter::new(
                    pat_span,
                    ArenaVec::new_in(&self.ast),
                    obj_pat,
                    Some(annot),
                    None,
                    false,
                    None,
                    false,
                    false,
                    &self.ast,
                ));
            } else if ref_param.is_some() || rest_annot_direct.is_some() {
                let sp = rest_span_for_empty.unwrap_or(params_span);
                let empty_id = BindingIdentifier::boxed(
                    sp,
                    Ident::from("_$$empty_props_placeholder$$"),
                    &self.ast,
                );
                let annot = rest_annot_direct.unwrap_or_else(|| {
                    self.build_props_readonly_type(params_span, Vec::new(), None)
                });
                fn_param_items.push(FormalParameter::new(
                    sp,
                    ArenaVec::new_in(&self.ast),
                    BindingPattern::BindingIdentifier(empty_id),
                    Some(annot),
                    None,
                    false,
                    None,
                    false,
                    false,
                    &self.ast,
                ));
            }

            if let Some(rp) = ref_param.take() {
                let rp_span = rp.span;
                fn_param_items.push(FormalParameter::new(
                    rp_span,
                    ArenaVec::new_in(&self.ast),
                    rp.local,
                    rp.type_annotation,
                    rp.initializer.map(|init| ArenaBox::new_in(init, &self.ast)),
                    rp.optional,
                    None,
                    false,
                    false,
                    &self.ast,
                ));
                // Remember that we need the React 18 forwardRef wrapper!
                ref_param = Some(FlowComponentParameter::new(
                    rp_span,
                    FlowComponentParameterName::Identifier(IdentifierName::boxed(
                        rp_span,
                        Ident::from("ref"),
                        &self.ast,
                    )),
                    BindingPattern::BindingIdentifier(BindingIdentifier::boxed(
                        rp_span,
                        Ident::from("ref"),
                        &self.ast,
                    )),
                    None,
                    false,
                    None,
                    true,
                    &self.ast,
                ));
            }
        }

        let mut body = comp.body.take().expect("checked body.is_some() above");
        self.visit_statements(&mut body.statements);
        let return_type = self.make_react_node_return_type(body.span);

        let orig_id = comp.id.take_in(&self.ast);
        let orig_name = orig_id.name;
        let orig_id_span = orig_id.span;
        let has_ref_wrapper = ref_param.is_some();

        let fn_name = if has_ref_wrapper {
            Ident::from_str_in(&format!("{}_withRef", orig_name.as_str()), &self.ast)
        } else {
            orig_name
        };

        let formal_params = FormalParameters::boxed(
            params_span,
            FormalParameterKind::FormalParameter,
            fn_param_items,
            None,
            &self.ast,
        );
        let fn_node = Function::boxed(
            span,
            FunctionType::FunctionDeclaration,
            Some(BindingIdentifier::new(orig_id_span, fn_name, &self.ast)),
            false,
            comp.r#async,
            false,
            comp.type_parameters.take(),
            None,
            formal_params,
            Some(return_type),
            Some(body),
            &self.ast,
        );
        self.metadata.component_spans.push(span);

        if !has_ref_wrapper {
            match export {
                ExportWrapper::None => {
                    out.push(Statement::FunctionDeclaration(fn_node));
                }
                ExportWrapper::Named(exp_span) => {
                    out.push(Statement::ExportDeclaration(ExportDeclaration::boxed(
                        exp_span,
                        Declaration::FunctionDeclaration(fn_node),
                        &self.ast,
                    )));
                }
                ExportWrapper::Default(exp_span) => {
                    out.push(Statement::ExportDefaultDeclaration(
                        ExportDefaultDeclaration::boxed(
                            exp_span,
                            ExportDefaultDeclarationKind::FunctionDeclaration(fn_node),
                            &self.ast,
                        ),
                    ));
                }
            }
            return;
        }

        // React 18 `React.forwardRef` wrapper hoisted before the first reference.
        let react = Expression::new_identifier(span, Ident::from("React"), &self.ast);
        let forward_ref = IdentifierName::new(span, Ident::from("forwardRef"), &self.ast);
        let callee = Expression::StaticMemberExpression(StaticMemberExpression::boxed(
            span,
            react,
            forward_ref,
            false,
            &self.ast,
        ));
        let fn_ref = Expression::new_identifier(orig_id_span, fn_name, &self.ast);
        let args = ArenaVec::from_array_in([Argument::from(fn_ref)], &self.ast);
        let call = Expression::new_call_expression(span, callee, None, args, false, &self.ast);
        let pat = BindingPattern::BindingIdentifier(BindingIdentifier::boxed(
            orig_id_span,
            orig_name,
            &self.ast,
        ));
        let declarator = VariableDeclarator::new(span, pat, None, Some(call), false, &self.ast);
        let wrapper = Statement::VariableDeclaration(VariableDeclaration::boxed(
            span,
            VariableDeclarationKind::Const,
            ArenaVec::from_array_in([declarator], &self.ast),
            false,
            &self.ast,
        ));

        let insert_at = out
            .iter_mut()
            .position(|s| statement_references_name(s, orig_name.as_str()));
        if let Some(pos) = insert_at {
            out.insert(pos, wrapper);
        } else {
            out.push(wrapper);
        }
        out.push(Statement::FunctionDeclaration(fn_node));

        match export {
            ExportWrapper::None => {}
            ExportWrapper::Named(exp_span) => {
                let local = ModuleExportName::IdentifierReference(IdentifierReference::new(
                    orig_id_span,
                    orig_name,
                    &self.ast,
                ));
                let exported = ModuleExportName::IdentifierName(IdentifierName::new(
                    orig_id_span,
                    orig_name,
                    &self.ast,
                ));
                let spec = ExportSpecifier::new(
                    span,
                    local,
                    exported,
                    ImportOrExportKind::Value,
                    &self.ast,
                );
                out.push(Statement::ExportNamedDeclaration(
                    ExportNamedDeclaration::boxed(
                        exp_span,
                        ArenaVec::from_array_in([spec], &self.ast),
                        ImportOrExportKind::Value,
                        &self.ast,
                    ),
                ));
            }
            ExportWrapper::Default(exp_span) => {
                let id_ref = Expression::new_identifier(orig_id_span, orig_name, &self.ast);
                out.push(Statement::ExportDefaultDeclaration(
                    ExportDefaultDeclaration::boxed(
                        exp_span,
                        ExportDefaultDeclarationKind::from(id_ref),
                        &self.ast,
                    ),
                ));
            }
        }
    }
}

impl<'a> MutVisitor<'a> for ComponentLowerer<'a> {
    fn visit_function(&mut self, func: &mut Function<'a>) {
        if func.r#type == FunctionType::FlowHookDeclaration && !func.declare && func.body.is_some()
        {
            func.r#type = FunctionType::FunctionDeclaration;
            self.metadata.hook_spans.push(func.span);
        }
        walk_function(self, func);
    }

    fn visit_statements(&mut self, stmts: &mut ArenaVec<'a, Statement<'a>>) {
        if self.error.is_some() {
            return;
        }
        let old = stmts.take_in(&self.ast);
        let mut out = ArenaVec::with_capacity_in(old.len(), &self.ast);
        for mut stmt in old {
            if self.error.is_some() {
                break;
            }
            match &mut stmt {
                Statement::FlowComponentDeclaration(comp) => {
                    self.lower_component_into(comp, ExportWrapper::None, &mut out);
                    continue;
                }
                Statement::ExportDeclaration(exp) => {
                    let exp_span = exp.span;
                    if let Declaration::FlowComponentDeclaration(comp) = &mut exp.declaration {
                        self.lower_component_into(comp, ExportWrapper::Named(exp_span), &mut out);
                        continue;
                    }
                }
                Statement::ExportDefaultDeclaration(exp) => {
                    let exp_span = exp.span;
                    if let ExportDefaultDeclarationKind::FlowComponentDeclaration(comp) =
                        &mut exp.declaration
                    {
                        if comp.declare || comp.body.is_none() {
                            out.push(stmt);
                        } else {
                            self.lower_component_into(
                                comp,
                                ExportWrapper::Default(exp_span),
                                &mut out,
                            );
                        }
                        continue;
                    }
                }
                _ => {}
            }
            walk_statement(self, &mut stmt);
            out.push(stmt);
        }
        *stmts = out;
    }
}

pub fn lower_program<'a>(
    allocator: &'a Allocator,
    program: &mut Program<'a>,
    target: ReactRuntimeTarget,
) -> Result<BabelLoweringMetadata, BabelLoweringError> {
    let mut lowerer = ComponentLowerer {
        ast: AstBuilder::from_program(allocator, program),
        target,
        error: None,
        metadata: BabelLoweringMetadata::default(),
    };
    lowerer.visit_program(program);
    if let Some(err) = lowerer.error {
        Err(err)
    } else {
        Ok(lowerer.metadata)
    }
}
