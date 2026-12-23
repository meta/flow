/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Lowering of Flow record expressions (`R { a: 1 }` -> `new R({ a: 1 })`).

use flow_oxc_allocator::Allocator;
use flow_oxc_allocator::ArenaBox;
use flow_oxc_allocator::ArenaVec;
use flow_oxc_allocator::TakeIn;
use flow_oxc_ast::ast::*;
use flow_oxc_ast::builder::AstBuilder;

use super::visit::MutVisitor;
use super::visit::walk_expression;

struct RecordLowerer<'a> {
    ast: AstBuilder<'a>,
}

impl<'a> MutVisitor<'a> for RecordLowerer<'a> {
    fn visit_expression(&mut self, expr: &mut Expression<'a>) {
        walk_expression(self, expr);
        if let Expression::FlowRecordExpression(rec) = expr {
            let span = rec.span;
            let callee = rec.constructor.take_in(&self.ast);
            let obj = Expression::ObjectExpression(ArenaBox::new_in(
                rec.properties.take_in(&self.ast),
                &self.ast,
            ));
            let args = ArenaVec::from_array_in([Argument::from(obj)], &self.ast);
            *expr = Expression::new_new_expression(span, callee, None, args, &self.ast);
        }
    }
}

pub fn lower_program<'a>(allocator: &'a Allocator, program: &mut Program<'a>) {
    let mut lowerer = RecordLowerer {
        ast: AstBuilder::from_program(allocator, program),
    };
    lowerer.visit_program(program);
}
