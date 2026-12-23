// @lint-ignore-every LICENSELINT
use flow_oxc_ast::ast::AccessorProperty;
use flow_oxc_ast::ast::Expression;
use flow_oxc_ast::ast::FlowComponentDeclaration;
use flow_oxc_ast::ast::Function;
use flow_oxc_ast::ast::PropertyDefinition;
use flow_oxc_ast::ast::StaticBlock;
use flow_oxc_ast::ast::Super;
use flow_oxc_ast_visit::Visit;
use flow_oxc_ast_visit::walk;
use flow_oxc_syntax::scope::ScopeFlags;

/// Whether a method's parameters or body use `super` (a `SuperProperty` or `SuperCall`) bound to
/// the method itself.
///
/// Follows [`Contains`](https://tc39.es/ecma262/#sec-static-semantics-contains): nested
/// non-arrow functions, class field initializers and class static blocks have their own `super`
/// and are skipped, but arrow functions, class heritage, decorators and computed keys of nested
/// classes and object literals are searched, because they see the outer `super`.
///
/// This is what decides whether a method can be moved to another object, or rewritten to a
/// function expression, without changing its `[[HomeObject]]`.
pub trait ContainsSuper {
    fn contains_super(&self) -> bool;
}

impl ContainsSuper for Function<'_> {
    fn contains_super(&self) -> bool {
        let mut finder = SuperFinder { found: false };
        finder.visit_formal_parameters(&self.params);
        if let Some(body) = &self.body {
            finder.visit_function_body(body);
        }
        finder.found
    }
}

struct SuperFinder {
    found: bool,
}

impl<'a> Visit<'a> for SuperFinder {
    // Stop walking once `super` is found.
    fn visit_expression(&mut self, it: &Expression<'a>) {
        if !self.found {
            walk::walk_expression(self, it);
        }
    }

    // A nested non-arrow function has its own `[[HomeObject]]`, so its `super` isn't ours.
    // A method's computed key is visited by the parent node, not here.
    fn visit_function(&mut self, _it: &Function<'a>, _flags: ScopeFlags) {}

    // A nested Flow component declaration is a function boundary, so its `super` isn't ours.
    fn visit_flow_component_declaration(&mut self, _it: &FlowComponentDeclaration<'a>) {}

    // A field initializer runs with the class as its home object, so skip the value but keep
    // the decorators and computed key, which see the outer `super`.
    fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
        self.visit_decorators(&it.decorators);
        self.visit_property_key(&it.key);
    }

    // An accessor's initializer also runs with the class as its home object; keep the
    // decorators and computed key, which see the outer `super`.
    fn visit_accessor_property(&mut self, it: &AccessorProperty<'a>) {
        self.visit_decorators(&it.decorators);
        self.visit_property_key(&it.key);
    }

    // A static block has its own home object.
    fn visit_static_block(&mut self, _it: &StaticBlock<'a>) {}

    // Found.
    fn visit_super(&mut self, _it: &Super) {
        self.found = true;
    }
}

#[cfg(test)]
mod tests {
    use flow_oxc_allocator::Allocator;
    use flow_oxc_ast::ast::BindingIdentifier;
    use flow_oxc_ast::ast::Expression;
    use flow_oxc_ast::ast::FlowComponentParameters;
    use flow_oxc_ast::ast::FormalParameterKind;
    use flow_oxc_ast::ast::Function;
    use flow_oxc_ast::ast::FunctionBody;
    use flow_oxc_ast::ast::FunctionType;
    use flow_oxc_ast::ast::Statement;
    use flow_oxc_ast::ast::Super;
    use flow_oxc_ast::builder::DummyAstBuilder;
    use flow_oxc_span::SPAN;

    use super::ContainsSuper;

    #[test]
    fn stops_at_flow_component_declaration() {
        let allocator = Allocator::default();
        let ast = DummyAstBuilder::new(&allocator);

        let super_stmt = Statement::new_expression_statement(
            SPAN,
            Expression::Super(Super::boxed(SPAN, &ast)),
            &ast,
        );
        let mut comp_stmts = flow_oxc_allocator::ArenaVec::new_in(&ast);
        comp_stmts.push(super_stmt);
        let comp_body = FunctionBody::boxed(
            SPAN,
            flow_oxc_allocator::ArenaVec::new_in(&ast),
            comp_stmts,
            &ast,
        );
        let comp_params = FlowComponentParameters::boxed(
            SPAN,
            flow_oxc_allocator::ArenaVec::new_in(&ast),
            None,
            &ast,
        );
        let comp = Statement::new_flow_component_declaration(
            SPAN,
            BindingIdentifier::new(SPAN, "Foo", &ast),
            None,
            comp_params,
            None,
            Some(comp_body),
            false,
            false,
            &ast,
        );

        let mut outer_stmts = flow_oxc_allocator::ArenaVec::new_in(&ast);
        outer_stmts.push(comp);
        let outer_body = FunctionBody::boxed(
            SPAN,
            flow_oxc_allocator::ArenaVec::new_in(&ast),
            outer_stmts,
            &ast,
        );
        let outer_fn = Function::new(
            SPAN,
            FunctionType::FunctionExpression,
            None,
            false,
            false,
            false,
            None,
            None,
            flow_oxc_ast::ast::FormalParameters::boxed(
                SPAN,
                FormalParameterKind::FormalParameter,
                flow_oxc_allocator::ArenaVec::new_in(&ast),
                None,
                &ast,
            ),
            None,
            Some(outer_body),
            &ast,
        );
        assert!(!outer_fn.contains_super());

        // Sanity check: direct `super` inside the outer method IS detected.
        let mut direct_stmts = flow_oxc_allocator::ArenaVec::new_in(&ast);
        direct_stmts.push(Statement::new_expression_statement(
            SPAN,
            Expression::Super(Super::boxed(SPAN, &ast)),
            &ast,
        ));
        let direct_body = FunctionBody::boxed(
            SPAN,
            flow_oxc_allocator::ArenaVec::new_in(&ast),
            direct_stmts,
            &ast,
        );
        let direct_fn = Function::new(
            SPAN,
            FunctionType::FunctionExpression,
            None,
            false,
            false,
            false,
            None,
            None,
            flow_oxc_ast::ast::FormalParameters::boxed(
                SPAN,
                FormalParameterKind::FormalParameter,
                flow_oxc_allocator::ArenaVec::new_in(&ast),
                None,
                &ast,
            ),
            None,
            Some(direct_body),
            &ast,
        );
        assert!(direct_fn.contains_super());
    }
}
