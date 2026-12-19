/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::ops::Deref;

use dupe::Dupe;
use flow_aloc::ALoc;
use flow_common::js_number;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::ast;
use flow_parser::ast::expression::ExpressionInner;
use flow_parser::ast::expression::object::Key;
use flow_parser::ast::expression::object::NormalProperty;
use flow_parser::ast::expression::object::Property;
use flow_parser_utils::jsdoc_type::FuncAnnot;
use flow_parser_utils::jsdoc_type::JsdocTypeMap;

use crate::assertion_call_target::AssertionInfo;
use crate::nonvoid_return;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectThisMemberKind {
    Method,
    Get,
    Set,
    InitFunction,
}

pub struct ObjectThisMember<'a> {
    pub kind: ObjectThisMemberKind,
    pub prop_loc: ALoc,
    pub fn_loc: ALoc,
    pub name: Option<FlowSmolStr>,
    pub func: &'a ast::function::Function<ALoc, ALoc>,
    pub jsdoc_annot: Option<&'a ast::types::Annotation<ALoc, ALoc>>,
}

pub fn is_proto_key(key: &Key<ALoc, ALoc>) -> bool {
    matches!(key, Key::Identifier(id) if id.name.as_str() == "__proto__")
        || matches!(key, Key::StringLiteral((_, lit)) if lit.value.as_str() == "__proto__")
}

pub fn key_name(key: &Key<ALoc, ALoc>) -> Option<FlowSmolStr> {
    match key {
        Key::Identifier(id) => Some(id.name.dupe()),
        Key::StringLiteral((_, lit)) => Some(lit.value.dupe()),
        Key::NumberLiteral((_, num)) => js_number::numeric_property_name(num.value),
        Key::BigIntLiteral(_) | Key::Computed(_) | Key::PrivateName(_) => None,
    }
}

pub fn has_explicit_this_param(
    kind: ObjectThisMemberKind,
    func: &ast::function::Function<ALoc, ALoc>,
    jsdoc_annot: Option<&ast::types::Annotation<ALoc, ALoc>>,
) -> bool {
    if func.params.this_.is_some() {
        return true;
    }
    let Some(annot) = jsdoc_annot else {
        return false;
    };
    let allow_jsdoc_fn = match kind {
        ObjectThisMemberKind::Method => true,
        ObjectThisMemberKind::InitFunction => func.id.is_none(),
        ObjectThisMemberKind::Get | ObjectThisMemberKind::Set => false,
    };
    if !allow_jsdoc_fn {
        return false;
    }
    FuncAnnot::from_annot(annot)
        .and_then(|jf| jf.as_function())
        .is_some_and(|ft| ft.params.this.is_some())
}

/// Checks whether `func` contains any reference to `this` that binds to `func`'s own
/// `FunctionThisLoc` in `name_resolver` (including `this` expressions, `typeof this`,
/// `this is T` type guards, and `class` `extends`/decorators, while stopping at nested
/// non-arrow functions and class bodies).
pub fn uses_this(func: &ast::function::Function<ALoc, ALoc>) -> bool {
    use flow_parser::ast_visitor;
    use flow_parser::ast_visitor::AstVisitor;

    struct ObjectThisFinder {
        found: bool,
    }

    impl<'ast> AstVisitor<'ast, ALoc> for ObjectThisFinder {
        fn normalize_loc(loc: &'ast ALoc) -> &'ast ALoc {
            loc
        }

        fn normalize_type(type_: &'ast ALoc) -> &'ast ALoc {
            type_
        }

        fn this_expression(
            &mut self,
            _loc: &'ast ALoc,
            _expr: &'ast ast::expression::This<ALoc>,
        ) -> Result<(), !> {
            self.found = true;
            Ok(())
        }

        fn typeof_identifier(&mut self, id: &'ast ast::Identifier<ALoc, ALoc>) -> Result<(), !> {
            if id.name.as_str() == "this" {
                self.found = true;
            }
            Ok(())
        }

        fn type_guard(&mut self, guard: &'ast ast::types::TypeGuard<ALoc, ALoc>) -> Result<(), !> {
            if guard.guard.0.name.as_str() == "this" {
                self.found = true;
            }
            ast_visitor::type_guard_default(self, guard)
        }

        fn class_(
            &mut self,
            _loc: &'ast ALoc,
            cls: &'ast ast::class::Class<ALoc, ALoc>,
        ) -> Result<(), !> {
            if let Some(extends) = &cls.extends {
                let Ok(()) = self.class_extends(extends);
            }
            for dec in cls.class_decorators.iter() {
                let Ok(()) = self.class_decorator(dec);
            }
            Ok(())
        }

        fn function_declaration(
            &mut self,
            _loc: &'ast ALoc,
            _stmt: &'ast ast::function::Function<ALoc, ALoc>,
        ) -> Result<(), !> {
            Ok(())
        }

        fn function_expression_or_method(
            &mut self,
            _loc: &'ast ALoc,
            _expr: &'ast ast::function::Function<ALoc, ALoc>,
        ) -> Result<(), !> {
            Ok(())
        }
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

pub fn has_known_return_type(
    kind: ObjectThisMemberKind,
    fn_loc: &ALoc,
    func: &ast::function::Function<ALoc, ALoc>,
    jsdoc_annot: Option<&ast::types::Annotation<ALoc, ALoc>>,
    assertion_calls: &BTreeMap<ALoc, AssertionInfo>,
) -> bool {
    if kind == ObjectThisMemberKind::Set {
        return true;
    }
    if !matches!(func.return_, ast::function::ReturnAnnot::Missing(_)) {
        return true;
    }
    if let Some(annot) = jsdoc_annot {
        match kind {
            ObjectThisMemberKind::Get => return true,
            ObjectThisMemberKind::Set => return true,
            ObjectThisMemberKind::Method | ObjectThisMemberKind::InitFunction => {
                match FuncAnnot::from_annot(annot) {
                    Some(jf) => {
                        if let Some(ft) = jf.as_function()
                            && !matches!(
                                ft.return_,
                                ast::types::function::ReturnAnnotation::Missing(_)
                            )
                        {
                            return true;
                        }
                    }
                    None => {
                        // A non-function JSDoc annotation on a method/init casts the whole value.
                        return true;
                    }
                }
            }
        }
    }
    !func.generator && !nonvoid_return::might_have_nonvoid_return(fn_loc, func, assertion_calls)
}

pub fn is_deferred_this_method(
    member: &ObjectThisMember<'_>,
    assertion_calls: &BTreeMap<ALoc, AssertionInfo>,
) -> bool {
    !has_explicit_this_param(member.kind, member.func, member.jsdoc_annot)
        && uses_this(member.func)
        && !has_known_return_type(
            member.kind,
            &member.fn_loc,
            member.func,
            member.jsdoc_annot,
            assertion_calls,
        )
}

pub fn object_this_members<'a>(
    obj: &'a ast::expression::Object<ALoc, ALoc>,
    jsdoc_types: &'a JsdocTypeMap<ALoc>,
) -> Vec<ObjectThisMember<'a>> {
    let mut members = Vec::new();
    for prop in obj.properties.iter() {
        let Property::NormalProperty(normal_prop) = prop else {
            continue;
        };
        let jsdoc_annot = jsdoc_types.object_property(normal_prop.loc());
        match normal_prop {
            NormalProperty::Method {
                loc,
                key,
                value: (fn_loc, func),
            } => {
                members.push(ObjectThisMember {
                    kind: ObjectThisMemberKind::Method,
                    prop_loc: loc.dupe(),
                    fn_loc: fn_loc.dupe(),
                    name: key_name(key),
                    func,
                    jsdoc_annot,
                });
            }
            NormalProperty::Get {
                loc,
                key,
                value: (fn_loc, func),
                ..
            } => {
                members.push(ObjectThisMember {
                    kind: ObjectThisMemberKind::Get,
                    prop_loc: loc.dupe(),
                    fn_loc: fn_loc.dupe(),
                    name: key_name(key),
                    func,
                    jsdoc_annot,
                });
            }
            NormalProperty::Set {
                loc,
                key,
                value: (fn_loc, func),
                ..
            } => {
                members.push(ObjectThisMember {
                    kind: ObjectThisMemberKind::Set,
                    prop_loc: loc.dupe(),
                    fn_loc: fn_loc.dupe(),
                    name: key_name(key),
                    func,
                    jsdoc_annot,
                });
            }
            NormalProperty::Init {
                loc,
                key,
                value,
                shorthand: false,
            } if !is_proto_key(key) => {
                if let ExpressionInner::Function {
                    loc: fn_loc,
                    inner: func,
                } = value.deref()
                {
                    members.push(ObjectThisMember {
                        kind: ObjectThisMemberKind::InitFunction,
                        prop_loc: loc.dupe(),
                        fn_loc: fn_loc.dupe(),
                        name: key_name(key),
                        func,
                        jsdoc_annot,
                    });
                }
            }
            NormalProperty::Init { .. } => {}
        }
    }
    members
}

pub fn object_has_this_using_member(
    obj: &ast::expression::Object<ALoc, ALoc>,
    jsdoc_types: &JsdocTypeMap<ALoc>,
) -> bool {
    object_this_members(obj, jsdoc_types)
        .iter()
        .any(|m| !has_explicit_this_param(m.kind, m.func, m.jsdoc_annot) && uses_this(m.func))
}
