/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;

use dupe::Dupe;
use flow_parser::ast;
use flow_parser::ast_visitor::AstVisitor;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Super,
    This,
}

pub struct Finder<Loc: Dupe + Ord> {
    pub acc: BTreeMap<Loc, Kind>,
}

impl<Loc: Dupe + Ord> Finder<Loc> {
    pub fn new() -> Self {
        Self {
            acc: BTreeMap::new(),
        }
    }
}

impl<Loc: Dupe + Ord> AstVisitor<'_, Loc> for Finder<Loc> {
    fn normalize_loc(loc: &Loc) -> &Loc {
        loc
    }

    fn normalize_type(type_: &Loc) -> &Loc {
        type_
    }

    fn this_expression(&mut self, loc: &Loc, _expr: &ast::expression::This<Loc>) -> Result<(), !> {
        self.acc.insert(loc.dupe(), Kind::This);
        Ok(())
    }

    fn super_expression(
        &mut self,
        loc: &Loc,
        _expr: &ast::expression::Super<Loc>,
    ) -> Result<(), !> {
        self.acc.insert(loc.dupe(), Kind::Super);
        Ok(())
    }

    // Any mentions of `this` in these constructs would reference
    // the `this` within those structures, so we ignore them
    fn class_(&mut self, _loc: &Loc, _cls: &ast::class::Class<Loc, Loc>) -> Result<(), !> {
        Ok(())
    }

    fn record_declaration(
        &mut self,
        _loc: &Loc,
        _r: &ast::statement::RecordDeclaration<Loc, Loc>,
    ) -> Result<(), !> {
        Ok(())
    }

    fn function_declaration(
        &mut self,
        _loc: &Loc,
        _f: &ast::function::Function<Loc, Loc>,
    ) -> Result<(), !> {
        Ok(())
    }

    fn function_expression_or_method(
        &mut self,
        _loc: &Loc,
        _f: &ast::function::Function<Loc, Loc>,
    ) -> Result<(), !> {
        Ok(())
    }

    fn component_declaration(
        &mut self,
        _loc: &Loc,
        _c: &ast::statement::ComponentDeclaration<Loc, Loc>,
    ) -> Result<(), !> {
        Ok(())
    }
}

pub fn function_uses_this<Loc: Dupe + Ord>(func: &ast::function::Function<Loc, Loc>) -> bool {
    let mut finder = Finder::new();
    let Ok(()) = finder.function_body_any(&func.body);
    if !finder.acc.values().any(|kind| matches!(kind, Kind::This)) {
        let Ok(()) = finder.function_params(&func.params);
    }
    finder.acc.values().any(|kind| matches!(kind, Kind::This))
}

/// Checks whether `func` contains any reference to `this` that binds to `func`'s own
/// `FunctionThisLoc` (including `this` expressions, `typeof this`, top-level `this is T` type
/// guards, and nested `class` `extends`/decorators/member computed keys, while stopping at nested
/// non-arrow functions, class member bodies, record declarations, and component declarations).
pub fn function_uses_this_binding<Loc: Dupe + Ord>(
    func: &ast::function::Function<Loc, Loc>,
) -> bool {
    use flow_parser::ast_visitor;

    struct ObjectThisFinder {
        found: bool,
    }

    impl<'ast, Loc: Dupe + Ord> AstVisitor<'ast, Loc> for ObjectThisFinder {
        fn normalize_loc(loc: &'ast Loc) -> &'ast Loc {
            loc
        }

        fn normalize_type(type_: &'ast Loc) -> &'ast Loc {
            type_
        }

        fn this_expression(
            &mut self,
            _loc: &'ast Loc,
            _expr: &'ast ast::expression::This<Loc>,
        ) -> Result<(), !> {
            self.found = true;
            Ok(())
        }

        fn typeof_identifier(&mut self, id: &'ast ast::Identifier<Loc, Loc>) -> Result<(), !> {
            if id.name.as_str() == "this" {
                self.found = true;
            }
            Ok(())
        }

        fn class_(
            &mut self,
            _loc: &'ast Loc,
            cls: &'ast ast::class::Class<Loc, Loc>,
        ) -> Result<(), !> {
            if let Some(extends) = &cls.extends {
                let Ok(()) = self.class_extends(extends);
            }
            for dec in cls.class_decorators.iter() {
                let Ok(()) = self.class_decorator(dec);
            }
            for elem in cls.body.body.iter() {
                match elem {
                    ast::class::BodyElement::Method(m) => {
                        for dec in m.decorators.iter() {
                            let Ok(()) = self.class_decorator(dec);
                        }
                        if let ast::expression::object::Key::Computed(ck) = &m.key {
                            let Ok(()) = self.computed_key(ck);
                        }
                    }
                    ast::class::BodyElement::Property(p) => {
                        for dec in p.decorators.iter() {
                            let Ok(()) = self.class_decorator(dec);
                        }
                        if let ast::expression::object::Key::Computed(ck) = &p.key {
                            let Ok(()) = self.computed_key(ck);
                        }
                    }
                    ast::class::BodyElement::PrivateField(pf) => {
                        for dec in pf.decorators.iter() {
                            let Ok(()) = self.class_decorator(dec);
                        }
                    }
                    ast::class::BodyElement::StaticBlock(_)
                    | ast::class::BodyElement::DeclareMethod(_)
                    | ast::class::BodyElement::AbstractMethod(_)
                    | ast::class::BodyElement::AbstractProperty(_)
                    | ast::class::BodyElement::IndexSignature(_) => {}
                }
            }
            Ok(())
        }

        fn record_declaration(
            &mut self,
            _loc: &'ast Loc,
            _r: &'ast ast::statement::RecordDeclaration<Loc, Loc>,
        ) -> Result<(), !> {
            Ok(())
        }

        fn function_declaration(
            &mut self,
            _loc: &'ast Loc,
            _stmt: &'ast ast::function::Function<Loc, Loc>,
        ) -> Result<(), !> {
            Ok(())
        }

        fn function_expression_or_method(
            &mut self,
            _loc: &'ast Loc,
            _expr: &'ast ast::function::Function<Loc, Loc>,
        ) -> Result<(), !> {
            Ok(())
        }

        fn component_declaration(
            &mut self,
            _loc: &'ast Loc,
            _c: &'ast ast::statement::ComponentDeclaration<Loc, Loc>,
        ) -> Result<(), !> {
            Ok(())
        }
    }

    if let ast::function::ReturnAnnot::TypeGuard(tg) = &func.return_
        && tg.guard.guard.0.name.as_str() == "this"
    {
        return true;
    }
    let mut finder = ObjectThisFinder { found: false };
    let Ok(()) = finder.function_params(&func.params);
    if !finder.found {
        let Ok(()) = finder.function_body_any(&func.body);
    }
    if !finder.found {
        let Ok(()) = finder.function_return_annotation(&func.return_);
    }
    if !finder.found
        && let Some(tparams) = &func.tparams
    {
        let Ok(()) = finder.type_params(&ast_visitor::TypeParamsContext::Function, tparams);
    }
    if !finder.found
        && let Some(pred) = &func.predicate
    {
        let Ok(()) = finder.predicate(pred);
    }
    finder.found
}
