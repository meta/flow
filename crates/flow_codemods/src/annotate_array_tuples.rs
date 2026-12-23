/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;

use dupe::Dupe;
use dupe::IterDupedExt;
use dupe::OptionDupedExt;
use flow_aloc::ALoc;
use flow_analysis::scope_api::ScopeInfo;
use flow_analysis::scope_builder;
use flow_common_ty::ty;
use flow_common_ty::ty::ALocTy;
use flow_common_ty::ty::Elt;
use flow_common_ty::ty::TupleElement;
use flow_common_ty::ty::Ty;
use flow_common_ty::ty_utils;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;
use flow_parser::ast;
use flow_parser::ast::class;
use flow_parser::ast::expression;
use flow_parser::ast::expression::Expression;
use flow_parser::ast::expression::ExpressionInner;
use flow_parser::ast::function;
use flow_parser::ast::jsx;
use flow_parser::ast::pattern;
use flow_parser::ast::pattern::Pattern;
use flow_parser::ast::statement;
use flow_parser::ast::statement::StatementInner;
use flow_parser::ast::types;
use flow_parser::ast_visitor;
use flow_parser::ast_visitor::AstVisitor;
use flow_parser::loc::Loc;
use flow_parser::loc_sig::LocSig;
use flow_services_code_action::insert_type_utils::Acc;
use flow_services_code_action::insert_type_utils::UnitStats;
use flow_services_code_action::insert_type_utils::error;
use flow_typing_errors::error_message::ErrorMessage;
use flow_typing_errors::flow_error::FlowError;
use flow_typing_type::type_::type_or_type_desc::ErrorTypeDesc;
use flow_typing_type::type_::type_or_type_desc::TypeOrTypeDescT;

use crate::utils::codemod_annotator;
use crate::utils::codemod_annotator::TyOrTypeAst;
use crate::utils::codemod_context;

/// Methods that mutate an array in a way incompatible with a fixed-length tuple (including
/// reordering like `.sort()` / `.reverse()`, which ARE valid on `Array<[A, B]>`).
const TUPLE_MUTATING_METHODS: &[&str] = &[
    "push",
    "pop",
    "shift",
    "unshift",
    "splice",
    "sort",
    "reverse",
    "fill",
    "copyWithin",
];

/// Methods that mutate array length/elements in ways that prevent annotating a non-empty array
/// declaration as `Array<[A, B]>` without checking push arguments. `.sort()` and `.reverse()`
/// preserve element types and are valid on `Array<[A, B]>`.
const ARRAY_CONTENT_MUTATING_METHODS: &[&str] = &[
    "push",
    "pop",
    "shift",
    "unshift",
    "splice",
    "fill",
    "copyWithin",
];

const ITERATING_ARRAY_METHODS: &[&str] = &[
    "map",
    "forEach",
    "filter",
    "flatMap",
    "reduce",
    "reduceRight",
    "sort",
    "some",
    "every",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
];

const PRODUCING_ARRAY_METHODS: &[&str] = &["map", "flatMap"];

const REACT_DEPS_HOOKS: &[&str] = &[
    "useMemo",
    "useCallback",
    "useEffect",
    "useLayoutEffect",
    "useInsertionEffect",
    "useImperativeHandle",
];

fn is_react_deps_hook_callee(callee: &Expression<Loc, Loc>) -> bool {
    match &**callee {
        ExpressionInner::Identifier { inner, .. } => {
            REACT_DEPS_HOOKS.contains(&inner.name.as_str())
        }
        ExpressionInner::Member { inner, .. } => matches!(
            &inner.property,
            expression::member::Property::PropertyIdentifier(p)
                if REACT_DEPS_HOOKS.contains(&p.name.as_str())
        ),
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetKind {
    Any,
    ArrayOfTuples,
    SingleTuple(usize),
}

impl TargetKind {
    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Any, x) | (x, Self::Any) => x,
            (Self::ArrayOfTuples, _) | (_, Self::ArrayOfTuples) => Self::ArrayOfTuples,
            (Self::SingleTuple(a), Self::SingleTuple(b)) => Self::SingleTuple(a.max(b)),
        }
    }
}

#[derive(Clone)]
struct VarDeclInfo {
    is_annotated: bool,
    init: Option<Expression<Loc, Loc>>,
}

#[derive(Clone)]
struct FnInfo {
    return_exprs: Vec<Expression<Loc, Loc>>,
    always_returns: bool,
    is_async: bool,
}

#[derive(Clone)]
struct CallInfo {
    loc: Loc,
    callee: Expression<Loc, Loc>,
    args: Vec<Expression<Loc, Loc>>,
    has_explicit_targs: bool,
    has_annotated_tuple_callback: bool,
}

#[derive(Clone)]
struct ForOfInfo {
    pat_loc: Loc,
    body_loc: Loc,
    binding_locs: Vec<Loc>,
    right: Expression<Loc, Loc>,
    is_array_pat: bool,
}

#[derive(Clone)]
struct JsxElemInfo {
    loc: Loc,
    prop_ident_locs: Vec<Loc>,
    prop_call_locs: Vec<Loc>,
}

#[derive(Default)]
struct FileIndex {
    ident_var_decls: HashMap<Loc, VarDeclInfo>,
    init_loc_to_var_def: HashMap<Loc, Loc>,
    destruct_decls: Vec<(Loc, usize, Vec<Loc>, Expression<Loc, Loc>)>,
    array_exprs: HashMap<Loc, Expression<Loc, Loc>>,
    inner_to_outer_array: HashMap<Loc, Loc>,
    cast_expr_locs: HashSet<Loc>,
    method_calls: Vec<(Loc, FlowSmolStr, bool, Vec<Expression<Loc, Loc>>)>,
    chained_calls: Vec<(Expression<Loc, Loc>, FlowSmolStr, Loc)>,
    all_calls: Vec<CallInfo>,
    new_calls: Vec<(Loc, Vec<Expression<Loc, Loc>>)>,
    for_of_loops: Vec<ForOfInfo>,
    spread_args: Vec<(Expression<Loc, Loc>, Loc)>,
    unannotated_fns: HashMap<Loc, FnInfo>,
    named_fn_defs: HashMap<Loc, Loc>,
    jsx_elements: Vec<JsxElemInfo>,
    index_writes: Vec<Loc>,
    ident_reassignments: Vec<Loc>,
    /// Self-transform reassignments like `xs = xs.sort(...).slice(...)` that preserve `Array<[A, B]>`
    /// but invalidate annotating `xs` as a 1D tuple `[A, B]`.
    self_chain_reassignments: Vec<Loc>,
}

struct IndexBuilder {
    index: FileIndex,
}

impl IndexBuilder {
    fn new() -> Self {
        Self {
            index: FileIndex::default(),
        }
    }

    fn record_fn(
        &mut self,
        fn_loc: Loc,
        return_: &function::ReturnAnnot<Loc, Loc>,
        is_async: bool,
        is_generator: bool,
        body: &function::Body<Loc, Loc>,
    ) {
        if is_generator || !matches!(return_, function::ReturnAnnot::Missing(_)) {
            return;
        }
        match body {
            function::Body::BodyExpression(e) => {
                self.index.unannotated_fns.insert(
                    fn_loc,
                    FnInfo {
                        return_exprs: vec![e.dupe()],
                        always_returns: true,
                        is_async,
                    },
                );
            }
            function::Body::BodyBlock((_, block)) => {
                let mut rets = Vec::new();
                let mut has_bare_return = false;
                for s in block.body.iter() {
                    collect_return_exprs(s, &mut rets, &mut has_bare_return);
                }
                if !rets.is_empty() {
                    self.index.unannotated_fns.insert(
                        fn_loc,
                        FnInfo {
                            return_exprs: rets,
                            always_returns: stmts_always_return(&block.body) && !has_bare_return,
                            is_async,
                        },
                    );
                }
            }
        }
    }
}

fn pattern_array_len(pat: &pattern::Array<Loc, Loc>) -> Option<usize> {
    if pat
        .elements
        .iter()
        .any(|e| matches!(e, pattern::array::Element::RestElement(_)))
    {
        return None;
    }
    let len = pat.elements.len();
    (len > 0).then_some(len)
}

fn collect_pattern_binding_locs(pat: &Pattern<Loc, Loc>, out: &mut Vec<Loc>) {
    match pat {
        Pattern::Identifier { inner, .. } => out.push(inner.name.loc.dupe()),
        Pattern::Array { inner, .. } => {
            for el in inner.elements.iter() {
                match el {
                    pattern::array::Element::NormalElement(ne) => {
                        collect_pattern_binding_locs(&ne.argument, out);
                    }
                    pattern::array::Element::RestElement(re) => {
                        collect_pattern_binding_locs(&re.argument, out);
                    }
                    pattern::array::Element::Hole(_) => {}
                }
            }
        }
        Pattern::Object { inner, .. } => {
            for prop in inner.properties.iter() {
                match prop {
                    pattern::object::Property::NormalProperty(np) => {
                        collect_pattern_binding_locs(&np.pattern, out);
                    }
                    pattern::object::Property::RestElement(re) => {
                        collect_pattern_binding_locs(&re.argument, out);
                    }
                }
            }
        }
        Pattern::Expression { .. } => {}
    }
}

fn collect_object_ident_locs(expr: &Expression<Loc, Loc>, out: &mut Vec<Loc>, depth: usize) {
    if depth > 3 {
        return;
    }
    match &**expr {
        ExpressionInner::Identifier { inner, .. } => out.push(inner.loc.dupe()),
        ExpressionInner::Object { inner, .. } => {
            for prop in inner.properties.iter() {
                if let expression::object::Property::NormalProperty(
                    expression::object::NormalProperty::Init { value, .. },
                ) = prop
                {
                    collect_object_ident_locs(value, out, depth + 1);
                }
            }
        }
        _ => {}
    }
}

fn arg_is_annotated_tuple_callback(expr: &Expression<Loc, Loc>) -> bool {
    let func = match &**expr {
        ExpressionInner::ArrowFunction { inner, .. } | ExpressionInner::Function { inner, .. } => {
            inner
        }
        _ => return false,
    };
    func.params.params.iter().any(|p| match p {
        function::Param::RegularParam {
            argument: Pattern::Array { inner, .. },
            ..
        } => matches!(inner.annot, types::AnnotationOrHint::Available(_)),
        _ => false,
    })
}

fn is_empty_array_expr(expr: &Expression<Loc, Loc>) -> bool {
    matches!(&**expr, ExpressionInner::Array { inner, .. } if inner.elements.is_empty())
}

fn is_null_expr(expr: &Expression<Loc, Loc>) -> bool {
    matches!(&**expr, ExpressionInner::NullLiteral { .. })
}

fn is_undefined_expr(expr: &Expression<Loc, Loc>) -> bool {
    match &**expr {
        ExpressionInner::Identifier { inner, .. } if inner.name.as_str() == "undefined" => true,
        ExpressionInner::Unary { inner, .. }
            if matches!(inner.operator, expression::UnaryOperator::Void) =>
        {
            true
        }
        _ => false,
    }
}

fn is_raw_primitive_literal(expr: &Expression<Loc, Loc>) -> bool {
    matches!(
        &**expr,
        ExpressionInner::StringLiteral { .. }
            | ExpressionInner::NumberLiteral { .. }
            | ExpressionInner::BooleanLiteral { .. }
    )
}

fn is_as_const_safe_element(expr: &Expression<Loc, Loc>) -> bool {
    match &**expr {
        ExpressionInner::Identifier { .. }
        | ExpressionInner::Member { .. }
        | ExpressionInner::OptionalMember { .. }
        | ExpressionInner::Call { .. }
        | ExpressionInner::OptionalCall { .. }
        | ExpressionInner::New { .. }
        | ExpressionInner::ArrowFunction { .. }
        | ExpressionInner::Function { .. }
        | ExpressionInner::NullLiteral { .. }
        | ExpressionInner::This { .. }
        | ExpressionInner::AsExpression { .. }
        | ExpressionInner::AsConstExpression { .. }
        | ExpressionInner::TypeCast { .. } => true,
        ExpressionInner::Unary { inner, .. }
            if matches!(inner.operator, expression::UnaryOperator::Void) =>
        {
            true
        }
        _ => false,
    }
}

fn is_as_const_safe_tuple(expr: &Expression<Loc, Loc>) -> bool {
    fixed_array_elements(expr)
        .is_some_and(|elems| !elems.is_empty() && elems.iter().all(is_as_const_safe_element))
}

fn expr_contains_no_obj_or_arr_lit(expr: &Expression<Loc, Loc>) -> bool {
    fixed_array_elements(expr).is_some_and(|elems| {
        !elems.is_empty()
            && elems.iter().all(|e| {
                !matches!(
                    &**e,
                    ExpressionInner::Object { .. } | ExpressionInner::Array { .. }
                )
            })
    })
}

fn is_optional_chain_expr(expr: &Expression<Loc, Loc>) -> bool {
    match &**expr {
        ExpressionInner::OptionalMember { .. } | ExpressionInner::OptionalCall { .. } => true,
        ExpressionInner::Member { inner, .. } => is_optional_chain_expr(&inner.object),
        ExpressionInner::Call { inner, .. } => is_optional_chain_expr(&inner.callee),
        _ => false,
    }
}

fn collect_return_exprs(
    stmt: &ast::statement::Statement<Loc, Loc>,
    out: &mut Vec<Expression<Loc, Loc>>,
    has_bare_return: &mut bool,
) {
    match &**stmt {
        StatementInner::Return { inner, .. } => match &inner.argument {
            Some(arg) => out.push(arg.dupe()),
            None => *has_bare_return = true,
        },
        StatementInner::Block { inner, .. } => {
            for s in inner.body.iter() {
                collect_return_exprs(s, out, has_bare_return);
            }
        }
        StatementInner::If { inner, .. } => {
            collect_return_exprs(&inner.consequent, out, has_bare_return);
            if let Some(alt) = &inner.alternate {
                collect_return_exprs(&alt.body, out, has_bare_return);
            }
        }
        StatementInner::Switch { inner, .. } => {
            for case in inner.cases.iter() {
                for s in case.consequent.iter() {
                    collect_return_exprs(s, out, has_bare_return);
                }
            }
        }
        StatementInner::Try { inner, .. } => {
            for s in inner.block.1.body.iter() {
                collect_return_exprs(s, out, has_bare_return);
            }
            if let Some(handler) = &inner.handler {
                for s in handler.body.1.body.iter() {
                    collect_return_exprs(s, out, has_bare_return);
                }
            }
            if let Some((_, fin)) = &inner.finalizer {
                for s in fin.body.iter() {
                    collect_return_exprs(s, out, has_bare_return);
                }
            }
        }
        StatementInner::For { inner, .. } => {
            collect_return_exprs(&inner.body, out, has_bare_return);
        }
        StatementInner::ForIn { inner, .. } => {
            collect_return_exprs(&inner.body, out, has_bare_return);
        }
        StatementInner::ForOf { inner, .. } => {
            collect_return_exprs(&inner.body, out, has_bare_return);
        }
        StatementInner::While { inner, .. } => {
            collect_return_exprs(&inner.body, out, has_bare_return);
        }
        StatementInner::DoWhile { inner, .. } => {
            collect_return_exprs(&inner.body, out, has_bare_return);
        }
        StatementInner::Labeled { inner, .. } => {
            collect_return_exprs(&inner.body, out, has_bare_return);
        }
        StatementInner::With { inner, .. } => {
            collect_return_exprs(&inner.body, out, has_bare_return);
        }
        StatementInner::Match { inner, .. } => {
            for case in inner.cases.iter() {
                collect_return_exprs(&case.body, out, has_bare_return);
            }
        }
        _ => {}
    }
}

fn stmts_have_switch_break(stmts: &[ast::statement::Statement<Loc, Loc>]) -> bool {
    stmts.iter().any(stmt_has_switch_break)
}

fn stmt_has_switch_break(stmt: &ast::statement::Statement<Loc, Loc>) -> bool {
    match &**stmt {
        StatementInner::Break { inner, .. } => inner.label.is_none(),
        StatementInner::Block { inner, .. } => stmts_have_switch_break(&inner.body),
        StatementInner::If { inner, .. } => {
            stmt_has_switch_break(&inner.consequent)
                || inner
                    .alternate
                    .as_ref()
                    .is_some_and(|alt| stmt_has_switch_break(&alt.body))
        }
        StatementInner::Try { inner, .. } => {
            stmts_have_switch_break(&inner.block.1.body)
                || inner
                    .handler
                    .as_ref()
                    .is_some_and(|h| stmts_have_switch_break(&h.body.1.body))
                || inner
                    .finalizer
                    .as_ref()
                    .is_some_and(|(_, f)| stmts_have_switch_break(&f.body))
        }
        StatementInner::Labeled { inner, .. } => stmt_has_switch_break(&inner.body),
        StatementInner::Match { inner, .. } => {
            inner.cases.iter().any(|c| stmt_has_switch_break(&c.body))
        }
        // Do not descend into nested loops/switch (their unlabeled `break` targets them, not us).
        _ => false,
    }
}

fn stmt_always_returns(stmt: &ast::statement::Statement<Loc, Loc>) -> bool {
    match &**stmt {
        StatementInner::Return { inner, .. } => inner.argument.is_some(),
        StatementInner::Throw { .. } => true,
        StatementInner::Block { inner, .. } => stmts_always_return(&inner.body),
        StatementInner::If { inner, .. } => {
            stmt_always_returns(&inner.consequent)
                && inner
                    .alternate
                    .as_ref()
                    .is_some_and(|alt| stmt_always_returns(&alt.body))
        }
        StatementInner::Switch { inner, .. } => {
            let has_default = inner.cases.iter().any(|c| c.test.is_none());
            let last_non_empty = inner.cases.last().is_some_and(|c| !c.consequent.is_empty());
            has_default
                && last_non_empty
                && inner.cases.iter().all(|c| {
                    c.consequent.is_empty()
                        || (!stmts_have_switch_break(&c.consequent)
                            && stmts_always_return(&c.consequent))
                })
        }
        _ => false,
    }
}

fn stmts_always_return(stmts: &[ast::statement::Statement<Loc, Loc>]) -> bool {
    for stmt in stmts {
        if stmt_has_switch_break(stmt) {
            return false;
        }
        if stmt_always_returns(stmt) {
            return true;
        }
    }
    false
}

fn collect_jsx_prop_refs(
    opening: &jsx::Opening<Loc, Loc>,
    ident_out: &mut Vec<Loc>,
    call_out: &mut Vec<Loc>,
) {
    for attr in opening.attributes.iter() {
        if let jsx::OpeningAttribute::Attribute(a) = attr
            && let Some(jsx::attribute::Value::ExpressionContainer((_, ec))) = &a.value
            && let jsx::expression_container::Expression::Expression(expr) = &ec.expression
        {
            match &**expr {
                ExpressionInner::Identifier { inner, .. } => {
                    ident_out.push(inner.loc.dupe());
                }
                ExpressionInner::Call { loc, .. } => {
                    call_out.push(loc.dupe());
                }
                _ => {}
            }
        }
    }
}

fn unwrap_self_preserving_array_chain(mut expr: Expression<Loc, Loc>) -> Expression<Loc, Loc> {
    while let ExpressionInner::Call { inner: call, .. } = &*expr
        && let ExpressionInner::Member { inner: mem, .. } = &*call.callee
        && let expression::member::Property::PropertyIdentifier(prop) = &mem.property
        && matches!(
            prop.name.as_str(),
            "filter" | "slice" | "sort" | "reverse" | "toSorted" | "toReversed"
        )
    {
        expr = mem.object.dupe();
    }
    expr
}

fn record_write_expr(expr: &Expression<Loc, Loc>, out: &mut Vec<Loc>) {
    if let ExpressionInner::Member { inner: mem, .. } = &**expr {
        let is_index_or_length = match &mem.property {
            expression::member::Property::PropertyExpression(_) => true,
            expression::member::Property::PropertyIdentifier(p) => p.name.as_str() == "length",
            expression::member::Property::PropertyPrivateName(_) => false,
        };
        if is_index_or_length {
            // Peel one level of member indexing so `rows[0][1] = ...` marks `rows` too.
            match &*mem.object {
                ExpressionInner::Member {
                    inner: inner_mem, ..
                } => out.push(inner_mem.object.loc().dupe()),
                _ => out.push(mem.object.loc().dupe()),
            }
        }
    }
}

fn collect_pattern_writes(
    pat: &Pattern<Loc, Loc>,
    index_writes: &mut Vec<Loc>,
    ident_reassignments: &mut Vec<Loc>,
) {
    match pat {
        Pattern::Identifier { inner, .. } => {
            ident_reassignments.push(inner.name.loc.dupe());
        }
        Pattern::Expression { inner, .. } => {
            record_write_expr(inner, index_writes);
        }
        Pattern::Array { inner, .. } => {
            for el in inner.elements.iter() {
                match el {
                    pattern::array::Element::NormalElement(ne) => {
                        collect_pattern_writes(&ne.argument, index_writes, ident_reassignments);
                    }
                    pattern::array::Element::RestElement(re) => {
                        collect_pattern_writes(&re.argument, index_writes, ident_reassignments);
                    }
                    pattern::array::Element::Hole(_) => {}
                }
            }
        }
        Pattern::Object { inner, .. } => {
            for prop in inner.properties.iter() {
                match prop {
                    pattern::object::Property::NormalProperty(np) => {
                        collect_pattern_writes(&np.pattern, index_writes, ident_reassignments);
                    }
                    pattern::object::Property::RestElement(re) => {
                        collect_pattern_writes(&re.argument, index_writes, ident_reassignments);
                    }
                }
            }
        }
    }
}

impl<'ast> AstVisitor<'ast, Loc> for IndexBuilder {
    fn normalize_loc(loc: &'ast Loc) -> &'ast Loc {
        loc
    }
    fn normalize_type(type_: &'ast Loc) -> &'ast Loc {
        type_
    }

    fn jsx_element(&mut self, loc: &'ast Loc, elem: &'ast jsx::Element<Loc, Loc>) -> Result<(), !> {
        let mut prop_ident_locs = Vec::new();
        let mut prop_call_locs = Vec::new();
        collect_jsx_prop_refs(
            &elem.opening_element,
            &mut prop_ident_locs,
            &mut prop_call_locs,
        );
        if !prop_ident_locs.is_empty() || !prop_call_locs.is_empty() {
            self.index.jsx_elements.push(JsxElemInfo {
                loc: loc.dupe(),
                prop_ident_locs,
                prop_call_locs,
            });
        }
        ast_visitor::jsx_element_default(self, loc, elem)
    }

    fn expression(&mut self, expr: &'ast Expression<Loc, Loc>) -> Result<(), !> {
        match &**expr {
            ExpressionInner::Array { loc, inner } => {
                self.index.array_exprs.insert(loc.dupe(), expr.dupe());
                for el in inner.elements.iter() {
                    if let expression::ArrayElement::Expression(e) = el
                        && matches!(&**e, ExpressionInner::Array { .. })
                    {
                        self.index
                            .inner_to_outer_array
                            .insert(e.loc().dupe(), loc.dupe());
                    }
                }
            }
            ExpressionInner::AsExpression { inner, .. } => {
                self.index
                    .cast_expr_locs
                    .insert(inner.expression.loc().dupe());
            }
            ExpressionInner::AsConstExpression { inner, .. } => {
                self.index
                    .cast_expr_locs
                    .insert(inner.expression.loc().dupe());
            }
            ExpressionInner::TypeCast { inner, .. } => {
                self.index
                    .cast_expr_locs
                    .insert(inner.expression.loc().dupe());
            }
            ExpressionInner::New { loc, inner } => {
                if let Some(arg_list) = &inner.arguments {
                    let args: Vec<Expression<Loc, Loc>> = arg_list
                        .arguments
                        .iter()
                        .filter_map(|a| match a {
                            expression::ExpressionOrSpread::Expression(e) => Some(e.dupe()),
                            expression::ExpressionOrSpread::Spread(_) => None,
                        })
                        .collect();
                    self.index.new_calls.push((loc.dupe(), args));
                }
            }
            _ => {}
        }
        ast_visitor::expression_default(self, expr)
    }

    fn variable_declarator(
        &mut self,
        kind: ast::VariableKind,
        decl: &'ast statement::variable::Declarator<Loc, Loc>,
    ) -> Result<(), !> {
        match &decl.id {
            Pattern::Identifier { inner, .. } => {
                let def_loc = inner.name.loc.dupe();
                if let Some(init) = &decl.init {
                    self.index
                        .init_loc_to_var_def
                        .insert(init.loc().dupe(), def_loc.dupe());
                }
                self.index.ident_var_decls.insert(
                    def_loc,
                    VarDeclInfo {
                        is_annotated: matches!(inner.annot, types::AnnotationOrHint::Available(_)),
                        init: decl.init.clone(),
                    },
                );
            }
            Pattern::Array { loc, inner }
                if matches!(inner.annot, types::AnnotationOrHint::Missing(_)) =>
            {
                if let Some(len) = pattern_array_len(inner)
                    && let Some(init) = &decl.init
                {
                    let mut binding_locs = Vec::new();
                    collect_pattern_binding_locs(&decl.id, &mut binding_locs);
                    self.index
                        .destruct_decls
                        .push((loc.dupe(), len, binding_locs, init.dupe()));
                }
            }
            _ => {}
        }
        ast_visitor::variable_declarator_default(self, kind, decl)
    }

    fn for_of_statement(
        &mut self,
        loc: &'ast Loc,
        stmt: &'ast statement::ForOf<Loc, Loc>,
    ) -> Result<(), !> {
        if let statement::for_of::Left::LeftDeclaration((_, decl)) = &stmt.left
            && let Some(d) = decl.declarations.first()
        {
            let is_array_pat = matches!(
                &d.id,
                Pattern::Array { inner, .. } if pattern_array_len(inner).is_some()
            );
            let mut binding_locs = Vec::new();
            collect_pattern_binding_locs(&d.id, &mut binding_locs);
            if !binding_locs.is_empty() {
                self.index.for_of_loops.push(ForOfInfo {
                    pat_loc: d.id.loc().dupe(),
                    body_loc: stmt.body.loc().dupe(),
                    binding_locs,
                    right: stmt.right.dupe(),
                    is_array_pat,
                });
            }
        }
        ast_visitor::for_of_statement_default(self, loc, stmt)
    }

    fn assignment(
        &mut self,
        loc: &'ast Loc,
        expr: &'ast expression::Assignment<Loc, Loc>,
    ) -> Result<(), !> {
        match &expr.left {
            Pattern::Identifier { inner, .. } if expr.operator.is_none() => {
                // `x = x.sort(...).slice(...)` preserves `Array<[A, B]>` (never 1D tuples);
                // any other reassignment (`x = g()`, `x = x.concat(...)`, `x += ...`) blocks both.
                let is_self_chain = matches!(
                    &*unwrap_self_preserving_array_chain(expr.right.dupe()),
                    ExpressionInner::Identifier { inner: rid, .. } if rid.name == inner.name.name
                );
                if is_self_chain {
                    self.index
                        .self_chain_reassignments
                        .push(inner.name.loc.dupe());
                } else {
                    self.index.ident_reassignments.push(inner.name.loc.dupe());
                }
            }
            _ => {
                collect_pattern_writes(
                    &expr.left,
                    &mut self.index.index_writes,
                    &mut self.index.ident_reassignments,
                );
            }
        }
        ast_visitor::assignment_default(self, loc, expr)
    }

    fn update_expression(
        &mut self,
        loc: &'ast Loc,
        expr: &'ast expression::Update<Loc, Loc>,
    ) -> Result<(), !> {
        record_write_expr(&expr.argument, &mut self.index.index_writes);
        ast_visitor::update_expression_default(self, loc, expr)
    }

    fn optional_call(
        &mut self,
        loc: &'ast Loc,
        expr: &'ast expression::OptionalCall<Loc, Loc>,
    ) -> Result<(), !> {
        if let ExpressionInner::OptionalMember { inner: mem, .. } = &*expr.call.callee
            && let expression::member::Property::PropertyIdentifier(prop) = &mem.member.property
            && TUPLE_MUTATING_METHODS.contains(&prop.name.as_str())
        {
            match &*mem.member.object {
                ExpressionInner::Member {
                    inner: inner_mem, ..
                } => self.index.index_writes.push(inner_mem.object.loc().dupe()),
                _ => self.index.index_writes.push(mem.member.object.loc().dupe()),
            }
        }
        ast_visitor::optional_call_default(self, loc, expr)
    }

    fn call(&mut self, loc: &'ast Loc, expr: &'ast expression::Call<Loc, Loc>) -> Result<(), !> {
        let mut plain_args = Vec::new();
        for arg in expr.arguments.arguments.iter() {
            match arg {
                expression::ExpressionOrSpread::Spread(sp) => {
                    self.index
                        .spread_args
                        .push((sp.argument.dupe(), loc.dupe()));
                }
                expression::ExpressionOrSpread::Expression(e) => {
                    plain_args.push(e.dupe());
                }
            }
        }
        let has_annotated_tuple_callback = plain_args.iter().any(arg_is_annotated_tuple_callback);
        self.index.all_calls.push(CallInfo {
            loc: loc.dupe(),
            callee: expr.callee.dupe(),
            args: plain_args.clone(),
            has_explicit_targs: expr.targs.is_some(),
            has_annotated_tuple_callback,
        });
        if let ExpressionInner::Member { inner: mem, .. } = &*expr.callee
            && let expression::member::Property::PropertyIdentifier(prop) = &mem.property
        {
            let has_spread = expr
                .arguments
                .arguments
                .iter()
                .any(|a| matches!(a, expression::ExpressionOrSpread::Spread(_)));
            // Also detect inner-row mutations like `rows[0].push(3)`.
            if TUPLE_MUTATING_METHODS.contains(&prop.name.as_str())
                && let ExpressionInner::Member {
                    inner: inner_mem, ..
                } = &*mem.object
            {
                self.index.index_writes.push(inner_mem.object.loc().dupe());
            }
            self.index.method_calls.push((
                mem.object.loc().dupe(),
                prop.name.dupe(),
                has_spread,
                plain_args,
            ));
            self.index
                .chained_calls
                .push((mem.object.dupe(), prop.name.dupe(), loc.dupe()));
        }
        ast_visitor::call_default(self, loc, expr)
    }

    fn arrow_function(
        &mut self,
        loc: &'ast Loc,
        func: &'ast function::Function<Loc, Loc>,
    ) -> Result<(), !> {
        self.record_fn(
            loc.dupe(),
            &func.return_,
            func.async_,
            func.generator,
            &func.body,
        );
        ast_visitor::arrow_function_default(self, loc, func)
    }

    fn function_expression(
        &mut self,
        loc: &'ast Loc,
        func: &'ast function::Function<Loc, Loc>,
    ) -> Result<(), !> {
        self.record_fn(
            loc.dupe(),
            &func.return_,
            func.async_,
            func.generator,
            &func.body,
        );
        ast_visitor::function_expression_default(self, loc, func)
    }

    fn function_declaration(
        &mut self,
        loc: &'ast Loc,
        func: &'ast function::Function<Loc, Loc>,
    ) -> Result<(), !> {
        if let Some(id) = &func.id {
            self.index.named_fn_defs.insert(id.loc.dupe(), loc.dupe());
        }
        self.record_fn(
            loc.dupe(),
            &func.return_,
            func.async_,
            func.generator,
            &func.body,
        );
        ast_visitor::function_declaration_default(self, loc, func)
    }

    fn class_method(&mut self, meth: &'ast class::Method<Loc, Loc>) -> Result<(), !> {
        if matches!(meth.kind, class::MethodKind::Method) {
            let (fn_loc, func) = &meth.value;
            self.record_fn(
                fn_loc.dupe(),
                &func.return_,
                func.async_,
                func.generator,
                &func.body,
            );
        }
        ast_visitor::class_method_default(self, meth)
    }
}

fn fixed_array_elements(expr: &Expression<Loc, Loc>) -> Option<Vec<Expression<Loc, Loc>>> {
    let ExpressionInner::Array { inner, .. } = &**expr else {
        return None;
    };
    if inner.elements.is_empty() {
        return None;
    }
    let mut elems = Vec::with_capacity(inner.elements.len());
    for el in inner.elements.iter() {
        match el {
            expression::ArrayElement::Expression(e) => elems.push(e.dupe()),
            _ => return None,
        }
    }
    Some(elems)
}

fn array_has_spread_elements(expr: &Expression<Loc, Loc>) -> bool {
    matches!(
        &**expr,
        ExpressionInner::Array { inner, .. }
            if !inner.elements.is_empty()
                && inner.elements.iter().any(|e| matches!(e, expression::ArrayElement::Spread(_)))
                && !inner.elements.iter().any(|e| matches!(e, expression::ArrayElement::Hole(_)))
    )
}

fn all_elements_are_arrays(expr: &Expression<Loc, Loc>) -> bool {
    let ExpressionInner::Array { inner, .. } = &**expr else {
        return false;
    };
    !inner.elements.is_empty()
        && inner.elements.iter().all(|el| {
            matches!(
                el,
                expression::ArrayElement::Expression(e)
                    if matches!(&**e, ExpressionInner::Array { .. })
            )
        })
}

fn collect_array_branches(
    expr: &Expression<Loc, Loc>,
    out: &mut Vec<Expression<Loc, Loc>>,
    has_null: &mut bool,
    has_undefined: &mut bool,
) -> bool {
    if is_null_expr(expr) {
        *has_null = true;
        return true;
    }
    if is_undefined_expr(expr) {
        *has_undefined = true;
        return true;
    }
    match &**expr {
        ExpressionInner::Array { .. } => {
            out.push(expr.dupe());
            true
        }
        ExpressionInner::Conditional { inner, .. } => {
            collect_array_branches(&inner.consequent, out, has_null, has_undefined)
                && collect_array_branches(&inner.alternate, out, has_null, has_undefined)
        }
        ExpressionInner::Logical { inner, .. } => {
            if matches!(
                inner.operator,
                expression::LogicalOperator::NullishCoalesce | expression::LogicalOperator::Or
            ) {
                out.push(inner.left.dupe());
                collect_array_branches(&inner.right, out, has_null, has_undefined)
            } else {
                false
            }
        }
        ExpressionInner::Match { inner, .. } => {
            !inner.cases.is_empty()
                && inner
                    .cases
                    .iter()
                    .all(|c| collect_array_branches(&c.body, out, has_null, has_undefined))
        }
        _ => false,
    }
}

fn resolve_def_loc(scope_info: &ScopeInfo<Loc>, use_loc: &Loc) -> Option<Loc> {
    scope_info
        .def_of_use_opt(use_loc)
        .map(|def| def.locs.first().dupe())
}

fn unwrap_array_method_chain(mut expr: Expression<Loc, Loc>) -> Expression<Loc, Loc> {
    while let ExpressionInner::Call { inner: call, .. } = &*expr
        && let ExpressionInner::Member { inner: mem, .. } = &*call.callee
        && let expression::member::Property::PropertyIdentifier(prop) = &mem.property
        && matches!(
            prop.name.as_str(),
            "filter" | "slice" | "sort" | "reverse" | "concat" | "toSorted" | "toReversed"
        )
    {
        expr = mem.object.dupe();
    }
    expr
}

fn extract_producing_callback_loc(expr: &Expression<Loc, Loc>) -> Option<Loc> {
    let root = unwrap_array_method_chain(expr.dupe());
    let ExpressionInner::Call { inner: call, .. } = &*root else {
        return None;
    };
    if let ExpressionInner::Member { inner: mem, .. } = &*call.callee
        && let expression::member::Property::PropertyIdentifier(prop) = &mem.property
        && PRODUCING_ARRAY_METHODS.contains(&prop.name.as_str())
        && let Some(expression::ExpressionOrSpread::Expression(cb)) =
            call.arguments.arguments.first()
    {
        return Some(cb.loc().dupe());
    }
    if let ExpressionInner::Identifier { inner: id, .. } = &*call.callee
        && matches!(id.name.as_str(), "compactMap" | "filterMap" | "flatMap")
        && let Some(expression::ExpressionOrSpread::Expression(cb)) =
            call.arguments.arguments.get(1)
    {
        return Some(cb.loc().dupe());
    }
    None
}

/// Trace through up to 3 hops of wrapper calls / local variables inside a blamed function's
/// return expressions (e.g. `() => editor.read(() => { const xs = compactMap(..., cb); return xs; })`)
/// to locate inner `.map` / `compactMap` callbacks that produce tuples.
fn collect_transitive_producing_callbacks(
    expr: &Expression<Loc, Loc>,
    scope_info: &ScopeInfo<Loc>,
    index: &FileIndex,
    out: &mut BTreeSet<Loc>,
    depth: usize,
) {
    if depth > 6 {
        return;
    }
    if let Some(cb_loc) = extract_producing_callback_loc(expr)
        && index.unannotated_fns.contains_key(&cb_loc)
    {
        out.insert(cb_loc);
        return;
    }
    match &**expr {
        ExpressionInner::Identifier { inner, .. } => {
            if let Some(def_loc) = resolve_def_loc(scope_info, &inner.loc)
                && let Some(vinfo) = index.ident_var_decls.get(&def_loc)
                && let Some(init) = &vinfo.init
            {
                collect_transitive_producing_callbacks(init, scope_info, index, out, depth + 1);
            }
        }
        ExpressionInner::Call { inner, .. } => {
            // Unwrap wrapper calls like `editor.read(() => ...)` or `useMemo(() => ..., deps)`
            for arg in inner.arguments.arguments.iter() {
                if let expression::ExpressionOrSpread::Expression(e) = arg
                    && let Some(finfo) = index.unannotated_fns.get(e.loc())
                {
                    for ret in &finfo.return_exprs {
                        collect_transitive_producing_callbacks(
                            ret,
                            scope_info,
                            index,
                            out,
                            depth + 1,
                        );
                    }
                }
            }
            if let ExpressionInner::Identifier { inner: cid, .. } = &*inner.callee
                && let Some(def_loc) = resolve_def_loc(scope_info, &cid.loc)
            {
                let fn_loc_opt = index.named_fn_defs.get(&def_loc).duped().or_else(|| {
                    index
                        .ident_var_decls
                        .get(&def_loc)
                        .and_then(|v| v.init.as_ref())
                        .map(|e| e.loc().dupe())
                });
                if let Some(fn_loc) = fn_loc_opt
                    && let Some(finfo) = index.unannotated_fns.get(&fn_loc)
                {
                    for ret in &finfo.return_exprs {
                        collect_transitive_producing_callbacks(
                            ret,
                            scope_info,
                            index,
                            out,
                            depth + 1,
                        );
                    }
                }
            }
        }
        _ => {}
    }
}

fn collect_non_lit_array_to_tuple_locs<L: Dupe + PartialOrd + Ord + PartialEq + Eq>(
    msg: &ErrorMessage<L>,
    loc_of_aloc: &dyn Fn(&L) -> Loc,
    file: &flow_parser::file_key::FileKey,
    out: &mut BTreeSet<Loc>,
) {
    match msg {
        ErrorMessage::ENonLitArrayToTuple((lower_ref, _), _) => {
            let loc = loc_of_aloc(&lower_ref.loc);
            if loc.source.as_ref() == Some(file) {
                out.insert(loc);
            }
        }
        ErrorMessage::EIncompatibleTypesWithUseOp(data) => {
            for branch in data.branches.iter() {
                collect_non_lit_array_to_tuple_locs(branch, loc_of_aloc, file, out);
            }
        }
        _ => {}
    }
}

fn ty_contains_literal(ty: &ALocTy) -> bool {
    match ty.as_ref() {
        Ty::StrLit(_) | Ty::NumLit(_) | Ty::BoolLit(_) => true,
        Ty::Union(_, t0, t1, rest) => std::iter::once(t0)
            .chain(std::iter::once(t1))
            .chain(rest.iter())
            .any(ty_contains_literal),
        _ => false,
    }
}

fn has_literal_mismatch_error(errors: &flow_typing_errors::flow_error::ErrorSet) -> bool {
    fn check_msg<L: Dupe + PartialOrd + Ord + PartialEq + Eq>(msg: &ErrorMessage<L>) -> bool {
        if let ErrorMessage::EIncompatibleTypesWithUseOp(data) = msg {
            if let (
                TypeOrTypeDescT::TypeDesc(ErrorTypeDesc::Normalized(Elt::Type(lower_ty))),
                TypeOrTypeDescT::TypeDesc(ErrorTypeDesc::Normalized(Elt::Type(upper_ty))),
            ) = (&data.lower_desc, &data.upper_desc)
                && matches!(lower_ty.as_ref(), Ty::Str | Ty::Num | Ty::Bool)
                && (ty_contains_literal(upper_ty) || matches!(upper_ty.as_ref(), Ty::Generic(_)))
            {
                return true;
            }
            if data.branches.iter().any(check_msg) {
                return true;
            }
        }
        false
    }
    errors
        .clone()
        .fold(false, |found, err| found || check_msg(err.msg_of_error()))
}

fn widen_top_level_literals(ty: ALocTy) -> ALocTy {
    match ty.as_ref() {
        Ty::StrLit(_) => Arc::new(Ty::Str),
        Ty::NumLit(_) => Arc::new(Ty::Num),
        Ty::BoolLit(_) => Arc::new(Ty::Bool),
        Ty::Union(from_annot, t0, t1, rest) => {
            let members: Vec<ALocTy> = std::iter::once(t0)
                .chain(std::iter::once(t1))
                .chain(rest.iter())
                .map(|m| widen_top_level_literals(m.dupe()))
                .collect();
            ty::mk_union(*from_annot, members).unwrap_or(ty)
        }
        _ => ty,
    }
}

fn strip_error_any_from_union(ty: ALocTy) -> ALocTy {
    if let Ty::Union(from_annot, t0, t1, rest) = ty.as_ref() {
        let non_err: Vec<ALocTy> = std::iter::once(t0)
            .chain(std::iter::once(t1))
            .chain(rest.iter())
            .filter(|m| !matches!(m.as_ref(), Ty::Any(ty::AnyKind::AnyError(_))))
            .cloned()
            .collect();
        if !non_err.is_empty() && non_err.len() < 2 + rest.len() {
            return ty::mk_union(*from_annot, non_err).unwrap_or(ty);
        }
    }
    ty
}

fn ty_has_literal_or_generic(ty: &ALocTy) -> bool {
    let members = ty::bk_union(ty);
    members.iter().any(|m| {
        matches!(
            m.as_ref(),
            Ty::StrLit(_) | Ty::NumLit(_) | Ty::BoolLit(_) | Ty::Generic(_)
        )
    })
}

fn ty_is_array_like(ty: &ALocTy) -> bool {
    let members = ty::bk_union(ty);
    members.iter().any(|m| match m.as_ref() {
        Ty::Arr(_) => true,
        Ty::Generic(deref!((sym, _, _))) => {
            matches!(
                sym.sym_name.as_str(),
                "Array" | "ReadonlyArray" | "$ReadOnlyArray"
            )
        }
        _ => false,
    })
}

fn ensure_undefined_in_ty(ty: ALocTy) -> ALocTy {
    let members = ty::bk_union(&ty);
    if members
        .iter()
        .any(|m| matches!(m.as_ref(), Ty::Undefined | Ty::Void))
    {
        return ty;
    }
    let mut all = members;
    all.push(Arc::new(Ty::Undefined));
    ty::mk_union(false, all)
        .map(|u| ty_utils::simplify_type(false, None, u))
        .unwrap_or(ty)
}

fn wrap_nullable_ty(ty: ALocTy, has_null: bool, has_undefined: bool) -> ALocTy {
    if !has_null && !has_undefined {
        return ty;
    }
    let mut members = vec![ty.dupe()];
    if has_null {
        members.push(Arc::new(Ty::Null));
    }
    if has_undefined {
        members.push(Arc::new(Ty::Undefined));
    }
    ty::mk_union(false, members)
        .map(|u| ty_utils::simplify_type(false, None, u))
        .unwrap_or(ty)
}

fn sym_from_unimportable_third_party(sym: &flow_common_ty::ty_symbol::Symbol<ALoc>) -> bool {
    sym.sym_def_loc.source().is_some_and(|fk| {
        let s = fk.as_str();
        s.contains("/third-party/node_modules/")
    })
}

fn ty_has_forbidden_parts(ty: &ALocTy) -> bool {
    match ty.as_ref() {
        Ty::Any(_) | Ty::Bot(_) => true,
        Ty::Generic(deref!((sym, _, targs))) => {
            matches!(sym.sym_name.as_str(), "MixedElement" | "FbtString")
                || sym_from_unimportable_third_party(sym)
                || targs
                    .as_ref()
                    .is_some_and(|args| args.iter().any(ty_has_forbidden_parts))
        }
        Ty::Arr(arr) => ty_has_forbidden_parts(&arr.arr_elt_t),
        Ty::Tup { elements, .. } => elements.iter().any(|el| match el {
            TupleElement::TupleElement { t, .. } | TupleElement::TupleSpread { t, .. } => {
                ty_has_forbidden_parts(t)
            }
        }),
        Ty::Union(_, t0, t1, rest) | Ty::Inter(t0, t1, rest) => std::iter::once(t0)
            .chain(std::iter::once(t1))
            .chain(rest.iter())
            .any(ty_has_forbidden_parts),
        Ty::Obj(obj) => obj.obj_props.iter().any(|p| match p {
            ty::Prop::NamedProp { prop, .. } => match prop {
                ty::NamedProp::Field { t, .. }
                | ty::NamedProp::Get(t)
                | ty::NamedProp::Set(t) => ty_has_forbidden_parts(t),
                ty::NamedProp::Method { fun: f, .. } => fun_has_forbidden_parts(f),
            },
            ty::Prop::CallProp(f) => fun_has_forbidden_parts(f),
            ty::Prop::SpreadProp(t) => ty_has_forbidden_parts(t),
            ty::Prop::MappedTypeProp {
                source,
                homomorphic,
                ..
            } => {
                ty_has_forbidden_parts(source)
                    || matches!(
                        homomorphic,
                        ty::MappedTypeHomomorphicFlag::SemiHomomorphic(t) if ty_has_forbidden_parts(t)
                    )
            }
        }),
        Ty::Fun(f) => fun_has_forbidden_parts(f),
        _ => false,
    }
}

fn fun_has_forbidden_parts(f: &ty::FunT<ALoc>) -> bool {
    f.fun_params
        .iter()
        .any(|(_, t, _)| ty_has_forbidden_parts(t))
        || f.fun_rest_param
            .as_ref()
            .is_some_and(|(_, t)| ty_has_forbidden_parts(t))
        || match &f.fun_return {
            ty::ReturnT::ReturnType(t) => ty_has_forbidden_parts(t),
            ty::ReturnT::TypeGuard(_, _, t_opt) => {
                t_opt.as_ref().is_some_and(ty_has_forbidden_parts)
            }
        }
}

fn tuple_is_heterogeneous(slots: &[ALocTy]) -> bool {
    slots.len() >= 2 && slots.windows(2).any(|w| w[0] != w[1])
}

fn all_anonymous_objects(exprs: &[Expression<Loc, Loc>]) -> bool {
    !exprs.is_empty()
        && exprs
            .iter()
            .all(|e| matches!(&**e, ExpressionInner::Object { .. }))
}

fn mk_tuple_ty(slots: Vec<ALocTy>) -> ALocTy {
    let elements: Arc<[TupleElement<ALoc>]> = slots
        .into_iter()
        .map(|t| TupleElement::TupleElement {
            name: None,
            t,
            polarity: ty::Polarity::Neutral,
            optional: false,
        })
        .collect();
    Arc::new(Ty::Tup {
        elements,
        inexact: false,
    })
}

fn mk_readonly_tuple_ty(slots: Vec<ALocTy>) -> ALocTy {
    Arc::new(Ty::Utility(ty::Utility::ReadOnly(mk_tuple_ty(slots))))
}

fn mk_array_ty(elt: ALocTy) -> ALocTy {
    Arc::new(Ty::Arr(ty::ArrT {
        arr_elt_t: elt,
        arr_readonly: false,
    }))
}

fn fn_returns_tuple_of_len(finfo: &FnInfo, len: usize) -> bool {
    let mut branches = Vec::new();
    let mut has_null = false;
    let mut has_undefined = false;
    for ret in &finfo.return_exprs {
        if !collect_array_branches(ret, &mut branches, &mut has_null, &mut has_undefined) {
            return false;
        }
    }
    !branches.is_empty()
        && branches.iter().all(|b| {
            fixed_array_elements(b).is_some_and(|els| els.len() == len)
                || array_has_spread_elements(b)
        })
}

struct RestParamMutationChecker {
    rest_name: FlowSmolStr,
    mutated_or_escaped: bool,
}

impl<'ast> AstVisitor<'ast, Loc> for RestParamMutationChecker {
    fn normalize_loc(loc: &'ast Loc) -> &'ast Loc {
        loc
    }
    fn normalize_type(type_: &'ast Loc) -> &'ast Loc {
        type_
    }

    fn call(&mut self, loc: &'ast Loc, expr: &'ast expression::Call<Loc, Loc>) -> Result<(), !> {
        if let ExpressionInner::Member { inner: mem, .. } = &*expr.callee
            && let ExpressionInner::Identifier { inner: obj, .. } = &*mem.object
            && obj.name == self.rest_name
            && let expression::member::Property::PropertyIdentifier(prop) = &mem.property
            && TUPLE_MUTATING_METHODS.contains(&prop.name.as_str())
        {
            self.mutated_or_escaped = true;
        }
        // Passing `args` directly as a non-spread call argument (`mutateInPlace(args)`) may
        // require mutable `Array<T>`.
        for arg in expr.arguments.arguments.iter() {
            if let expression::ExpressionOrSpread::Expression(e) = arg
                && let ExpressionInner::Identifier { inner: id, .. } = &**e
                && id.name == self.rest_name
            {
                self.mutated_or_escaped = true;
            }
        }
        ast_visitor::call_default(self, loc, expr)
    }

    fn optional_call(
        &mut self,
        loc: &'ast Loc,
        expr: &'ast expression::OptionalCall<Loc, Loc>,
    ) -> Result<(), !> {
        if let ExpressionInner::OptionalMember { inner: mem, .. } = &*expr.call.callee
            && let ExpressionInner::Identifier { inner: obj, .. } = &*mem.member.object
            && obj.name == self.rest_name
            && let expression::member::Property::PropertyIdentifier(prop) = &mem.member.property
            && TUPLE_MUTATING_METHODS.contains(&prop.name.as_str())
        {
            self.mutated_or_escaped = true;
        }
        ast_visitor::optional_call_default(self, loc, expr)
    }

    fn return_(
        &mut self,
        loc: &'ast Loc,
        stmt: &'ast statement::Return<Loc, Loc>,
    ) -> Result<(), !> {
        if let Some(arg) = &stmt.argument
            && let ExpressionInner::Identifier { inner: id, .. } = &**arg
            && id.name == self.rest_name
        {
            self.mutated_or_escaped = true;
        }
        ast_visitor::return_default(self, loc, stmt)
    }

    fn assignment(
        &mut self,
        loc: &'ast Loc,
        expr: &'ast expression::Assignment<Loc, Loc>,
    ) -> Result<(), !> {
        let mut writes = Vec::new();
        let mut reassigns = Vec::new();
        collect_pattern_writes(&expr.left, &mut writes, &mut reassigns);
        // Check direct or destructured member writes on `rest_name`.
        let mut left_mentions_rest = false;
        fn pat_writes_rest(pat: &Pattern<Loc, Loc>, name: &FlowSmolStr) -> bool {
            match pat {
                Pattern::Expression { inner, .. } => {
                    matches!(
                        &***inner,
                        ExpressionInner::Member { inner: mem, .. }
                            if matches!(&*mem.object, ExpressionInner::Identifier { inner: obj, .. } if obj.name == *name)
                    )
                }
                Pattern::Array { inner, .. } => inner.elements.iter().any(|el| match el {
                    pattern::array::Element::NormalElement(ne) => {
                        pat_writes_rest(&ne.argument, name)
                    }
                    pattern::array::Element::RestElement(re) => pat_writes_rest(&re.argument, name),
                    pattern::array::Element::Hole(_) => false,
                }),
                Pattern::Object { inner, .. } => inner.properties.iter().any(|prop| match prop {
                    pattern::object::Property::NormalProperty(np) => {
                        pat_writes_rest(&np.pattern, name)
                    }
                    pattern::object::Property::RestElement(re) => {
                        pat_writes_rest(&re.argument, name)
                    }
                }),
                Pattern::Identifier { .. } => false,
            }
        }
        if pat_writes_rest(&expr.left, &self.rest_name) {
            left_mentions_rest = true;
        }
        if left_mentions_rest {
            self.mutated_or_escaped = true;
        }
        ast_visitor::assignment_default(self, loc, expr)
    }

    fn update_expression(
        &mut self,
        loc: &'ast Loc,
        expr: &'ast expression::Update<Loc, Loc>,
    ) -> Result<(), !> {
        if let ExpressionInner::Member { inner: mem, .. } = &*expr.argument
            && let ExpressionInner::Identifier { inner: obj, .. } = &*mem.object
            && obj.name == self.rest_name
        {
            self.mutated_or_escaped = true;
        }
        ast_visitor::update_expression_default(self, loc, expr)
    }
}

struct TParamParamNamesCollector {
    tparam_name: FlowSmolStr,
    param_names: Vec<FlowSmolStr>,
}

impl<'ast> AstVisitor<'ast, Loc> for TParamParamNamesCollector {
    fn normalize_loc(loc: &'ast Loc) -> &'ast Loc {
        loc
    }
    fn normalize_type(type_: &'ast Loc) -> &'ast Loc {
        type_
    }

    fn function_param(&mut self, param: &'ast function::Param<Loc, Loc>) -> Result<(), !> {
        if let function::Param::RegularParam {
            argument: Pattern::Identifier { inner, .. },
            ..
        } = param
            && let types::AnnotationOrHint::Available(a) = &inner.annot
            && matches!(
                &*a.annotation,
                types::TypeInner::Generic { inner: ag, .. }
                    if matches!(&ag.id, types::generic::Identifier::Unqualified(aid) if aid.name == self.tparam_name)
            )
        {
            self.param_names.push(inner.name.name.dupe());
        }
        ast_visitor::function_param_default(self, param)
    }

    fn function_rest_param(&mut self, rest: &'ast function::RestParam<Loc, Loc>) -> Result<(), !> {
        if let Pattern::Identifier { inner, .. } = &rest.argument
            && let types::AnnotationOrHint::Available(a) = &inner.annot
            && matches!(
                &*a.annotation,
                types::TypeInner::Generic { inner: ag, .. }
                    if matches!(&ag.id, types::generic::Identifier::Unqualified(aid) if aid.name == self.tparam_name)
            )
        {
            self.param_names.push(inner.name.name.dupe());
        }
        ast_visitor::function_rest_param_default(self, rest)
    }
}

fn rest_param_mutated_in_body(body: &function::Body<Loc, Loc>, rest_name: &FlowSmolStr) -> bool {
    let mut checker = RestParamMutationChecker {
        rest_name: rest_name.dupe(),
        mutated_or_escaped: false,
    };
    let Ok(()) = checker.function_body_any(body);
    checker.mutated_or_escaped
}

fn any_tparam_param_mutated_in_fn(func: &function::Function<Loc, Loc>, tparam_name: &str) -> bool {
    let mut collector = TParamParamNamesCollector {
        tparam_name: FlowSmolStr::from(tparam_name),
        param_names: Vec::new(),
    };
    let Ok(()) = collector.function_params(&func.params);
    let Ok(()) = collector.function_body_any(&func.body);
    collector
        .param_names
        .iter()
        .any(|p| rest_param_mutated_in_body(&func.body, p))
}

/// Optional `--fix-generic-bounds` pass: adds `| []` to `ReadonlyArray<...>` bounds used in
/// homomorphic mapped types (`{[K in keyof T]: ...}`) across functions, hooks, function types,
/// and `declare function`, and relaxes mutable `Array<...>` rest parameter bounds to
/// `ReadonlyArray<...>`.
struct GenericBoundsFixer {
    local_aliases: HashMap<FlowSmolStr, types::Type<Loc, Loc>>,
    fixed: usize,
}

impl GenericBoundsFixer {
    fn new(prog: &ast::Program<Loc, Loc>) -> Self {
        let mut local_aliases = HashMap::new();
        for stmt in prog.statements.iter() {
            let alias = match &**stmt {
                StatementInner::TypeAlias { inner, .. } => Some(inner),
                StatementInner::ExportNamedDeclaration { inner, .. } => {
                    inner.declaration.as_ref().and_then(|d| match &**d {
                        StatementInner::TypeAlias { inner, .. } => Some(inner),
                        _ => None,
                    })
                }
                _ => None,
            };
            if let Some(a) = alias {
                local_aliases.insert(a.id.name.dupe(), a.right.clone());
            }
        }
        Self {
            local_aliases,
            fixed: 0,
        }
    }

    fn is_readonly_array_or_alias(&self, ty: &types::Type<Loc, Loc>, depth: usize) -> bool {
        if depth > 4 {
            return false;
        }
        let types::TypeInner::Generic { inner, .. } = &**ty else {
            return false;
        };
        let types::generic::Identifier::Unqualified(id) = &inner.id else {
            return false;
        };
        if matches!(id.name.as_str(), "ReadonlyArray" | "$ReadOnlyArray") {
            return true;
        }
        self.local_aliases
            .get(&id.name)
            .is_some_and(|rhs| self.is_readonly_array_or_alias(rhs, depth + 1))
    }

    fn union_has_empty_tuple(ty: &types::Type<Loc, Loc>) -> bool {
        match &**ty {
            types::TypeInner::Tuple { inner, .. } => inner.elements.is_empty(),
            types::TypeInner::Union { inner, .. } => {
                Self::union_has_empty_tuple(&inner.types.0)
                    || Self::union_has_empty_tuple(&inner.types.1)
                    || inner.types.2.iter().any(Self::union_has_empty_tuple)
            }
            _ => false,
        }
    }

    fn add_empty_tuple(ty: types::Type<Loc, Loc>) -> types::Type<Loc, Loc> {
        let empty = types::Type::new(types::TypeInner::Tuple {
            loc: Loc::none(),
            inner: Arc::new(types::Tuple {
                elements: Arc::from([]),
                inexact: false,
                comments: None,
            }),
        });
        types::Type::new(types::TypeInner::Union {
            loc: Loc::none(),
            inner: Arc::new(types::Union {
                types: (ty, empty, Vec::new()),
                comments: None,
            }),
        })
    }

    fn type_contains_mapped_keyof(
        &self,
        ty: &types::Type<Loc, Loc>,
        name: &str,
        depth: usize,
    ) -> bool {
        if depth > 4 {
            return false;
        }
        match &**ty {
            types::TypeInner::Object { inner, .. } => inner.properties.iter().any(|p| match p {
                types::object::Property::MappedType(mt) => matches!(
                    &*mt.source_type,
                    types::TypeInner::Keyof { inner: ko, .. }
                        if matches!(
                            &*ko.argument,
                            types::TypeInner::Generic { inner: g, .. }
                                if matches!(&g.id, types::generic::Identifier::Unqualified(id) if id.name.as_str() == name)
                        )
                ),
                _ => false,
            }),
            types::TypeInner::Generic { inner, .. } => {
                if let Some(targs) = &inner.targs {
                    if targs
                        .arguments
                        .iter()
                        .any(|a| self.type_contains_mapped_keyof(a, name, depth + 1))
                    {
                        return true;
                    }
                    if let types::generic::Identifier::Unqualified(id) = &inner.id
                        && let Some(rhs) = self.local_aliases.get(&id.name)
                    {
                        for arg in targs.arguments.iter() {
                            if let types::TypeInner::Generic { inner: ag, .. } = &**arg
                                && let types::generic::Identifier::Unqualified(aid) = &ag.id
                                && aid.name.as_str() == name
                                && self.type_contains_any_mapped_keyof(rhs)
                            {
                                return true;
                            }
                        }
                    }
                }
                false
            }
            types::TypeInner::Function { inner, .. } => {
                inner.params.params.iter().any(|p| match &p.param {
                    types::function::ParamKind::Anonymous(t)
                    | types::function::ParamKind::Labeled { annot: t, .. } => {
                        self.type_contains_mapped_keyof(t, name, depth + 1)
                    }
                    _ => false,
                }) || inner.params.rest.as_ref().is_some_and(|r| match &r.argument.param {
                    types::function::ParamKind::Anonymous(t)
                    | types::function::ParamKind::Labeled { annot: t, .. } => {
                        self.type_contains_mapped_keyof(t, name, depth + 1)
                    }
                    _ => false,
                }) || match &inner.return_ {
                    types::function::ReturnAnnotation::Available(t) => {
                        self.type_contains_mapped_keyof(&t.annotation, name, depth + 1)
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn type_contains_any_mapped_keyof(&self, ty: &types::Type<Loc, Loc>) -> bool {
        match &**ty {
            types::TypeInner::Object { inner, .. } => inner
                .properties
                .iter()
                .any(|p| matches!(p, types::object::Property::MappedType(_))),
            types::TypeInner::Function { inner, .. } => {
                inner
                    .params
                    .rest
                    .as_ref()
                    .is_some_and(|r| match &r.argument.param {
                        types::function::ParamKind::Anonymous(t)
                        | types::function::ParamKind::Labeled { annot: t, .. } => {
                            self.type_contains_any_mapped_keyof(t)
                        }
                        _ => false,
                    })
                    || match &inner.return_ {
                        types::function::ReturnAnnotation::Available(t) => {
                            self.type_contains_any_mapped_keyof(&t.annotation)
                        }
                        _ => false,
                    }
            }
            _ => false,
        }
    }

    fn type_uses_tparam_in_rest(ty: &types::Type<Loc, Loc>, name: &str) -> bool {
        match &**ty {
            types::TypeInner::Function { inner, .. } => inner.params.rest.as_ref().is_some_and(|r| {
                match &r.argument.param {
                    types::function::ParamKind::Anonymous(t)
                    | types::function::ParamKind::Labeled { annot: t, .. } => matches!(
                        &**t,
                        types::TypeInner::Generic { inner: g, .. }
                            if matches!(&g.id, types::generic::Identifier::Unqualified(id) if id.name.as_str() == name)
                    ),
                    _ => false,
                }
            }),
            _ => false,
        }
    }

    fn rewrite_function_type_tparams(&mut self, ft: &mut types::Function<Loc, Loc>) {
        let Some(tparams) = &ft.tparams else {
            return;
        };
        let mut changed = false;
        let mut new_params = Vec::with_capacity(tparams.params.len());
        for tp in tparams.params.iter() {
            let mut tp = tp.clone();
            if let types::AnnotationOrHint::Available(annot) = &tp.bound
                && !Self::union_has_empty_tuple(&annot.annotation)
            {
                let name = tp.name.name.as_str();
                let used_in_mapped = match &ft.return_ {
                    types::function::ReturnAnnotation::Available(r) => {
                        self.type_contains_mapped_keyof(&r.annotation, name, 0)
                    }
                    _ => false,
                } || ft.params.params.iter().any(|p| match &p.param {
                    types::function::ParamKind::Anonymous(t)
                    | types::function::ParamKind::Labeled { annot: t, .. } => {
                        self.type_contains_mapped_keyof(t, name, 0)
                    }
                    _ => false,
                });
                if used_in_mapped && self.is_readonly_array_or_alias(&annot.annotation, 0) {
                    tp.bound = types::AnnotationOrHint::Available(types::Annotation {
                        loc: annot.loc.dupe(),
                        annotation: Self::add_empty_tuple(annot.annotation.clone()),
                    });
                    self.fixed += 1;
                    changed = true;
                }
            }
            new_params.push(tp);
        }
        if changed {
            ft.tparams = Some(types::TypeParams {
                params: new_params.into(),
                ..tparams.clone()
            });
        }
    }
}

impl<'ast> AstVisitor<'ast, Loc> for GenericBoundsFixer {
    fn normalize_loc(loc: &'ast Loc) -> &'ast Loc {
        loc
    }
    fn normalize_type(type_: &'ast Loc) -> &'ast Loc {
        type_
    }

    fn map_function_type(
        &mut self,
        loc: &'ast Loc,
        ft: &'ast types::Function<Loc, Loc>,
    ) -> types::Function<Loc, Loc> {
        let mut ft = ast_visitor::map_function_type_default(self, loc, ft);
        self.rewrite_function_type_tparams(&mut ft);
        ft
    }

    fn map_function_(
        &mut self,
        loc: &'ast Loc,
        func: &'ast function::Function<Loc, Loc>,
    ) -> function::Function<Loc, Loc> {
        let mut func = ast_visitor::map_function_default(self, loc, func);
        let Some(tparams) = &func.tparams else {
            return func;
        };
        let mut changed = false;
        let mut new_params = Vec::with_capacity(tparams.params.len());
        for tp in tparams.params.iter() {
            let mut tp = tp.clone();
            if let types::AnnotationOrHint::Available(annot) = &tp.bound
                && !Self::union_has_empty_tuple(&annot.annotation)
            {
                let name = tp.name.name.as_str();
                let used_in_mapped = match &func.return_ {
                    function::ReturnAnnot::Available(r) => {
                        self.type_contains_mapped_keyof(&r.annotation, name, 0)
                    }
                    _ => false,
                } || func.params.params.iter().any(|p| match p {
                    function::Param::RegularParam {
                        argument: Pattern::Identifier { inner, .. },
                        ..
                    } => matches!(&inner.annot, types::AnnotationOrHint::Available(a) if self.type_contains_mapped_keyof(&a.annotation, name, 0)),
                    _ => false,
                });
                if used_in_mapped && self.is_readonly_array_or_alias(&annot.annotation, 0) {
                    tp.bound = types::AnnotationOrHint::Available(types::Annotation {
                        loc: annot.loc.dupe(),
                        annotation: Self::add_empty_tuple(annot.annotation.clone()),
                    });
                    self.fixed += 1;
                    changed = true;
                } else if let types::TypeInner::Generic { loc: gloc, inner: g } = &*annot.annotation
                    && let types::generic::Identifier::Unqualified(gid) = &g.id
                    && gid.name.as_str() == "Array"
                    && !any_tparam_param_mutated_in_fn(&func, name)
                    && (func.params.rest.as_ref().is_some_and(|r| match &r.argument {
                        Pattern::Identifier { inner, .. } => matches!(
                            &inner.annot,
                            types::AnnotationOrHint::Available(a)
                                if matches!(&*a.annotation, types::TypeInner::Generic { inner: ag, .. }
                                    if matches!(&ag.id, types::generic::Identifier::Unqualified(aid) if aid.name.as_str() == name))
                        ),
                        _ => false,
                    }) || tparams.params.iter().any(|other| matches!(
                        &other.bound,
                        types::AnnotationOrHint::Available(a)
                            if Self::type_uses_tparam_in_rest(&a.annotation, name)
                    )))
                {
                    let ro = types::Type::new(types::TypeInner::Generic {
                        loc: gloc.dupe(),
                        inner: Arc::new(types::Generic {
                            id: types::generic::Identifier::Unqualified(ast::Identifier::new(
                                ast::IdentifierInner {
                                    loc: Loc::none(),
                                    name: FlowSmolStr::new_inline("ReadonlyArray"),
                                    comments: None,
                                },
                            )),
                            targs: g.targs.clone(),
                            comments: g.comments.clone(),
                        }),
                    });
                    tp.bound = types::AnnotationOrHint::Available(types::Annotation {
                        loc: annot.loc.dupe(),
                        annotation: ro,
                    });
                    self.fixed += 1;
                    changed = true;
                }
            }
            new_params.push(tp);
        }
        if changed {
            func.tparams = Some(types::TypeParams {
                params: new_params.into(),
                ..tparams.clone()
            });
        }
        func
    }
}

pub struct AnnotateArrayTuplesMapper<'a, 'cx> {
    mapper: codemod_annotator::Mapper<'a, 'cx, UnitStats>,
    fix_generic_bounds: bool,
    var_annots: BTreeMap<Loc, ALocTy>,
    pattern_annots: BTreeMap<Loc, ALocTy>,
    expr_casts: BTreeMap<Loc, ALocTy>,
    expr_as_const: BTreeSet<Loc>,
    fn_return_annots: BTreeMap<Loc, ALocTy>,
}

impl<'a, 'cx> AnnotateArrayTuplesMapper<'a, 'cx> {
    pub fn new(
        max_type_size: i32,
        fix_generic_bounds: bool,
        cctx: &'a mut codemod_context::typed::TypedCodemodContext<'cx>,
    ) -> Self {
        let lint_severities = cctx.options.lint_severities.clone();
        Self {
            mapper: codemod_annotator::Mapper {
                added_annotations_locmap: BTreeMap::new(),
                wont_annotate_locs: BTreeSet::new(),
                codemod_error_locs: BTreeSet::new(),
                remote_converter: None,
                cctx,
                default_any: false,
                generalize_maybe: false,
                generalize_react_mixed_element: false,
                lint_severities,
                max_type_size: max_type_size.max(1) as usize,
                merge_arrays: false,
                acc: Acc::empty(),
                _phantom: std::marker::PhantomData,
            },
            fix_generic_bounds,
            var_annots: BTreeMap::new(),
            pattern_annots: BTreeMap::new(),
            expr_casts: BTreeMap::new(),
            expr_as_const: BTreeSet::new(),
            fn_return_annots: BTreeMap::new(),
        }
    }

    pub fn acc(&self) -> Acc<UnitStats> {
        self.mapper.acc.clone()
    }

    fn query_ty(&mut self, loc: &Loc, widen_literals: bool) -> Option<ALocTy> {
        let t = match flow_services_code_action::insert_type::type_lookup_at_location(
            &self.mapper.cctx.typed_ast,
            loc.dupe(),
        ) {
            Ok(t) => t,
            Err(_) => {
                self.mapper
                    .acc
                    .error(loc, &error::Kind::MissingAnnotationOrNormalizerError);
                return None;
            }
        };
        let elt = match flow_services_code_action::insert_type::normalize(
            &mut self.mapper.cctx.cx,
            &self.mapper.cctx.file_sig,
            &self.mapper.cctx.typed_ast,
            false,
            loc.dupe(),
            &t,
        ) {
            Ok(elt) => elt,
            Err(_) => {
                self.mapper
                    .acc
                    .error(loc, &error::Kind::MissingAnnotationOrNormalizerError);
                return None;
            }
        };
        let ty = ty_utils::typify_elt(elt)?;
        let ty = strip_error_any_from_union(ty);
        let ty = if widen_literals {
            widen_top_level_literals(ty)
        } else {
            ty
        };
        let ty = ty_utils::simplify_type(false, None, ty);
        if ty_has_forbidden_parts(&ty) {
            return None;
        }
        match codemod_annotator::validate_ty(self.mapper.cctx, self.mapper.max_type_size as i32, ty)
        {
            Ok(valid) => Some(valid),
            Err(errs) => {
                for err in &errs {
                    self.mapper.acc.error(loc, err);
                }
                None
            }
        }
    }

    fn synthesize_slot_expr_ty(
        &mut self,
        el: &Expression<Loc, Loc>,
        preserve_literals: bool,
        depth: usize,
        col_has_empty_array: bool,
    ) -> Option<ALocTy> {
        if is_null_expr(el) {
            return Some(Arc::new(Ty::Null));
        }
        if is_undefined_expr(el) {
            return Some(Arc::new(Ty::Undefined));
        }
        if depth < 3
            && !col_has_empty_array
            && let Some(inner_elems) = fixed_array_elements(el)
        {
            if all_elements_are_arrays(el)
                && let Some(arr_ty) =
                    self.infer_array_of_tuples_inner(el, preserve_literals, true, false, depth + 1)
            {
                return Some(arr_ty);
            }
            if !all_elements_are_arrays(el)
                && let Some(inner_slots) = self.infer_tuple_slots_inner(
                    std::slice::from_ref(el),
                    None,
                    preserve_literals,
                    depth + 1,
                    inner_elems.len() == 1,
                )
            {
                if inner_elems.len() == 1 {
                    return Some(mk_readonly_tuple_ty(inner_slots));
                }
                if tuple_is_heterogeneous(&inner_slots) {
                    return Some(mk_tuple_ty(inner_slots));
                }
            }
        }
        let widen = !preserve_literals && is_raw_primitive_literal(el);
        let ty = self.query_ty(el.loc(), widen)?;
        if is_optional_chain_expr(el) {
            Some(ensure_undefined_in_ty(ty))
        } else {
            Some(ty)
        }
    }

    fn infer_tuple_slots(
        &mut self,
        exprs: &[Expression<Loc, Loc>],
        expected_len: Option<usize>,
        preserve_literals: bool,
    ) -> Option<Vec<ALocTy>> {
        self.infer_tuple_slots_inner(exprs, expected_len, preserve_literals, 0, false)
    }

    fn infer_tuple_slots_inner(
        &mut self,
        exprs: &[Expression<Loc, Loc>],
        expected_len: Option<usize>,
        preserve_literals: bool,
        depth: usize,
        allow_all_anon_objects: bool,
    ) -> Option<Vec<ALocTy>> {
        // Pre-scan which columns contain an empty array `[]` across branches so a sibling
        // 1-element array `[x]` in `cond ? [[], [x]] : [[x], []]` stays `Array<T>`, not `[T]`.
        let mut cols_with_empty_array: HashSet<usize> = HashSet::new();
        for expr in exprs {
            if let Some(elems) = fixed_array_elements(expr) {
                for (i, el) in elems.iter().enumerate() {
                    if is_empty_array_expr(el) {
                        cols_with_empty_array.insert(i);
                    }
                }
            }
        }

        let mut slot_entries: Vec<Vec<(Option<Expression<Loc, Loc>>, Option<ALocTy>)>> = Vec::new();
        let mut arity: Option<usize> = expected_len;
        let mut saw_concrete_tuple = false;
        let mut flat_elem_exprs: Vec<Expression<Loc, Loc>> = Vec::new();

        for expr in exprs {
            if let Some(elems) = fixed_array_elements(expr) {
                if let Some(n) = arity {
                    if elems.len() != n {
                        return None;
                    }
                } else {
                    arity = Some(elems.len());
                }
                if slot_entries.is_empty() {
                    slot_entries.resize_with(elems.len(), Vec::new);
                }
                for (i, el) in elems.iter().enumerate() {
                    flat_elem_exprs.push(el.dupe());
                    if is_empty_array_expr(el) {
                        slot_entries[i].push((Some(el.dupe()), None));
                    } else {
                        let t = self.synthesize_slot_expr_ty(
                            el,
                            true,
                            depth,
                            cols_with_empty_array.contains(&i),
                        )?;
                        slot_entries[i].push((Some(el.dupe()), Some(t)));
                    }
                }
                saw_concrete_tuple = true;
            } else if let ExpressionInner::Array { inner, .. } = &**expr
                && !inner.elements.is_empty()
                && !inner
                    .elements
                    .iter()
                    .any(|e| matches!(e, expression::ArrayElement::Hole(_)))
            {
                // Array literal containing one or more spreads of known tuples (e.g. `[a, b, ...pair]`).
                let mut expanded: Vec<(Option<Expression<Loc, Loc>>, Option<ALocTy>)> = Vec::new();
                for el in inner.elements.iter() {
                    match el {
                        expression::ArrayElement::Expression(e) => {
                            flat_elem_exprs.push(e.dupe());
                            if is_empty_array_expr(e) {
                                expanded.push((Some(e.dupe()), None));
                            } else {
                                let t = self.synthesize_slot_expr_ty(e, true, depth, false)?;
                                expanded.push((Some(e.dupe()), Some(t)));
                            }
                        }
                        expression::ArrayElement::Spread(sp) => {
                            let spread_ty = self.query_ty(sp.argument.loc(), false)?;
                            let Ty::Tup {
                                elements,
                                inexact: false,
                            } = spread_ty.as_ref()
                            else {
                                return None;
                            };
                            for tel in elements.iter() {
                                match tel {
                                    TupleElement::TupleElement { t, .. } => {
                                        expanded.push((None, Some(t.dupe())));
                                    }
                                    TupleElement::TupleSpread { .. } => return None,
                                }
                            }
                        }
                        expression::ArrayElement::Hole(_) => return None,
                    }
                }
                let len = expanded.len();
                if len == 0 {
                    return None;
                }
                if let Some(n) = arity
                    && len != n
                {
                    return None;
                }
                arity = Some(len);
                if slot_entries.is_empty() {
                    slot_entries.resize_with(len, Vec::new);
                }
                for (i, entry) in expanded.into_iter().enumerate() {
                    slot_entries[i].push(entry);
                }
                saw_concrete_tuple = true;
            } else {
                let branch_ty = self.query_ty(expr.loc(), false)?;
                let members = ty::bk_union(&branch_ty);
                let non_nullish: Vec<&ALocTy> = members
                    .iter()
                    .filter(|m| !matches!(m.as_ref(), Ty::Null | Ty::Void | Ty::Undefined))
                    .collect();
                let tup = if non_nullish.len() == 1
                    && let Ty::Tup {
                        elements,
                        inexact: false,
                    } = non_nullish[0].as_ref()
                {
                    Some(elements.clone())
                } else {
                    None
                }?;
                let len = tup.len();
                if let Some(n) = arity
                    && len != n
                {
                    return None;
                }
                arity = Some(len);
                if slot_entries.is_empty() {
                    slot_entries.resize_with(len, Vec::new);
                }
                for (i, el) in tup.iter().enumerate() {
                    match el {
                        TupleElement::TupleElement { t, .. } => {
                            slot_entries[i].push((None, Some(t.dupe())));
                        }
                        TupleElement::TupleSpread { .. } => return None,
                    }
                }
            }
        }

        if !saw_concrete_tuple || slot_entries.is_empty() {
            return None;
        }
        if !allow_all_anon_objects && all_anonymous_objects(&flat_elem_exprs) {
            return None;
        }
        let first_loc = exprs
            .first()
            .map(|e| e.loc().dupe())
            .unwrap_or_else(Loc::none);
        let mut merged = Vec::with_capacity(slot_entries.len());
        for col in slot_entries {
            let has_empty_arr = col.iter().any(|(_, t)| t.is_none());
            let concrete: Vec<(Option<Expression<Loc, Loc>>, ALocTy)> = col
                .into_iter()
                .filter_map(|(e, t)| t.map(|ty| (e, ty)))
                .collect();
            if concrete.is_empty() {
                return None;
            }
            if has_empty_arr && !concrete.iter().any(|(_, t)| ty_is_array_like(t)) {
                return None;
            }
            let sibling_keeps_lits = preserve_literals
                || concrete.iter().any(|(e_opt, t)| {
                    e_opt.as_ref().is_none_or(|e| !is_raw_primitive_literal(e))
                        && ty_has_literal_or_generic(t)
                });
            let tys: Vec<ALocTy> = concrete
                .into_iter()
                .map(|(e_opt, t)| {
                    if !sibling_keeps_lits && e_opt.as_ref().is_some_and(is_raw_primitive_literal) {
                        widen_top_level_literals(t)
                    } else {
                        t
                    }
                })
                .collect();
            let u = ty::mk_union(false, tys)?;
            let u = ty_utils::simplify_type(false, None, u);
            if ty_has_forbidden_parts(&u) {
                return None;
            }
            let u = match codemod_annotator::validate_ty(
                self.mapper.cctx,
                self.mapper.max_type_size as i32,
                u,
            ) {
                Ok(valid) => valid,
                Err(errs) => {
                    for err in &errs {
                        self.mapper.acc.error(&first_loc, err);
                    }
                    return None;
                }
            };
            merged.push(u);
        }
        Some(merged)
    }

    /// Infer `Array<[T0, T1, ...]>`, wrapping row tuples in `Readonly<...>` on `as` casts ONLY
    /// when a slot is a union type (so narrowed literal rows pass covariant subtyping without
    /// breaking mutable tuple consumers like `Point = [number, number]`).
    fn infer_array_of_tuples(
        &mut self,
        expr: &Expression<Loc, Loc>,
        preserve_literals: bool,
        allow_non_hetero: bool,
        readonly_union_rows: bool,
    ) -> Option<ALocTy> {
        self.infer_array_of_tuples_inner(
            expr,
            preserve_literals,
            allow_non_hetero,
            readonly_union_rows,
            0,
        )
    }

    fn infer_array_of_tuples_inner(
        &mut self,
        expr: &Expression<Loc, Loc>,
        preserve_literals: bool,
        allow_non_hetero: bool,
        readonly_union_rows: bool,
        depth: usize,
    ) -> Option<ALocTy> {
        let rows = fixed_array_elements(expr)?;
        if all_anonymous_objects(&rows) {
            return None;
        }
        let slots =
            self.infer_tuple_slots_inner(&rows, None, preserve_literals, depth, allow_non_hetero)?;
        if !allow_non_hetero && !tuple_is_heterogeneous(&slots) {
            return None;
        }
        let has_union_slot = slots.iter().any(|s| matches!(s.as_ref(), Ty::Union(..)));
        let row_ty = if readonly_union_rows && has_union_slot {
            mk_readonly_tuple_ty(slots)
        } else {
            mk_tuple_ty(slots)
        };
        Some(mk_array_ty(row_ty))
    }

    fn infer_fn_return_ty(
        &mut self,
        finfo: &FnInfo,
        preserve_literals: bool,
        allow_non_hetero: bool,
    ) -> Option<ALocTy> {
        if finfo.is_async {
            return None;
        }
        if finfo.return_exprs.len() == 1
            && all_elements_are_arrays(&finfo.return_exprs[0])
            && let Some(arr_ty) = self.infer_array_of_tuples(
                &finfo.return_exprs[0],
                preserve_literals,
                allow_non_hetero,
                false,
            )
        {
            return Some(wrap_nullable_ty(arr_ty, false, !finfo.always_returns));
        }
        let mut branches = Vec::new();
        let mut has_null = false;
        let mut has_undefined = !finfo.always_returns;
        for ret in &finfo.return_exprs {
            if !collect_array_branches(ret, &mut branches, &mut has_null, &mut has_undefined) {
                return None;
            }
        }
        if branches.is_empty() || branches.iter().all(all_elements_are_arrays) {
            return None;
        }
        let slots = self.infer_tuple_slots(&branches, None, preserve_literals)?;
        if !allow_non_hetero && !tuple_is_heterogeneous(&slots) {
            return None;
        }
        Some(wrap_nullable_ty(
            mk_tuple_ty(slots),
            has_null,
            has_undefined,
        ))
    }

    fn fallback_fn_returns_as_const(
        &mut self,
        finfo: &FnInfo,
        cast_expr_locs: &HashSet<Loc>,
    ) -> bool {
        let mut branches = Vec::new();
        let mut has_null = false;
        let mut has_undefined = false;
        for ret in &finfo.return_exprs {
            if !collect_array_branches(ret, &mut branches, &mut has_null, &mut has_undefined) {
                return false;
            }
        }
        if branches.is_empty() || branches.iter().all(all_elements_are_arrays) {
            return false;
        }
        if !branches
            .iter()
            .all(|b| expr_contains_no_obj_or_arr_lit(b) && !cast_expr_locs.contains(b.loc()))
        {
            return false;
        }
        for b in branches {
            self.expr_as_const.insert(b.loc().dupe());
        }
        true
    }

    pub fn program(&mut self, prog: ast::Program<Loc, Loc>) -> ast::Program<Loc, Loc> {
        let file = self.mapper.cctx.file.clone();
        let file_str = file.as_str();
        let is_generated = prog.all_comments.iter().any(|c| {
            let t: &str = &c.text;
            t.contains(concat!("@", "generated")) || t.contains("SignedSource<<")
        });
        let full_path = if std::path::Path::new(file_str).is_absolute() {
            std::path::PathBuf::from(file_str)
        } else {
            self.mapper.cctx.options.root.join(file_str)
        };
        let uses_comment_syntax = match std::fs::read_to_string(&full_path) {
            Ok(src) => src.contains("/*:") || src.contains("/*::"),
            Err(_) => false,
        };
        if file_str.ends_with(".js.flow")
            || file_str.ends_with(".d.ts")
            || file_str.contains("/node_modules/")
            || file_str.contains("/third-party/")
            || is_generated
            || uses_comment_syntax
        {
            return prog;
        }

        if self.fix_generic_bounds {
            let mut fixer = GenericBoundsFixer::new(&prog);
            let prog_ = fixer.map_program(&prog);
            if prog_ != prog {
                self.mapper.acc.changed_set.insert(file);
                self.mapper.acc.stats.number_of_annotations_added = fixer.fixed as i64;
            }
            return prog_;
        }

        let include_suppressions = self.mapper.cctx.cx.include_suppressions();
        let mut suppressions = self.mapper.cctx.error_suppressions.clone();
        let (errors, _warnings) = suppressions.filter_lints(
            self.mapper.cctx.cx.errors(),
            self.mapper.cctx.cx.aloc_tables(),
            include_suppressions,
            self.mapper.cctx.cx.severity_cover(),
        );
        if errors.is_empty() {
            return prog;
        }

        let preserve_literals = has_literal_mismatch_error(&errors);
        let reader = self.mapper.cctx.reader.clone();
        let err_locs_cell: std::cell::RefCell<BTreeSet<Loc>> =
            std::cell::RefCell::new(BTreeSet::new());
        let non_lit_tuple_locs_cell: std::cell::RefCell<BTreeSet<Loc>> =
            std::cell::RefCell::new(BTreeSet::new());
        errors.fold((), |(), error| {
            let loc_of_aloc = |aloc: &ALoc| reader.loc_of_aloc(aloc);
            collect_non_lit_array_to_tuple_locs(
                error.msg_of_error(),
                &loc_of_aloc,
                &file,
                &mut non_lit_tuple_locs_cell.borrow_mut(),
            );
            let _ = FlowError::map_loc_of_error(
                |aloc| {
                    let loc = reader.loc_of_aloc(&aloc);
                    if loc.source.as_ref() == Some(&file) {
                        err_locs_cell.borrow_mut().insert(loc);
                    }
                },
                error.clone(),
            );
        });
        let err_locs = err_locs_cell.into_inner();
        let non_lit_tuple_locs = non_lit_tuple_locs_cell.into_inner();
        if err_locs.is_empty() {
            return prog;
        }

        let is_ts_file = prog
            .loc
            .source
            .as_ref()
            .is_some_and(flow_common::files::has_ts_ext);
        let scope_info = scope_builder::program(
            self.mapper.cctx.options.enums,
            false,
            false,
            is_ts_file,
            &prog,
        );
        let mut builder = IndexBuilder::new();
        let Ok(()) = builder.program(&prog);
        let index = builder.index;

        let mut tuple_mutated_defs: HashSet<Loc> = HashSet::new();
        let mut array_mutated_defs: HashSet<Loc> = HashSet::new();
        let mut non_push_mutated_defs: HashSet<Loc> = HashSet::new();
        let mut spread_push_defs: HashSet<Loc> = HashSet::new();
        let mut push_args_by_def: HashMap<Loc, Vec<Expression<Loc, Loc>>> = HashMap::new();
        for (obj_loc, method_name, has_spread, args) in &index.method_calls {
            if let Some(def_loc) = resolve_def_loc(&scope_info, obj_loc) {
                if TUPLE_MUTATING_METHODS.contains(&method_name.as_str()) {
                    tuple_mutated_defs.insert(def_loc.dupe());
                }
                if ARRAY_CONTENT_MUTATING_METHODS.contains(&method_name.as_str()) {
                    array_mutated_defs.insert(def_loc.dupe());
                    if method_name.as_str() != "push" {
                        non_push_mutated_defs.insert(def_loc.dupe());
                    }
                }
                if method_name.as_str() == "push"
                    && let Some(vinfo) = index.ident_var_decls.get(&def_loc)
                    && !vinfo.is_annotated
                    && vinfo.init.as_ref().is_some_and(is_empty_array_expr)
                {
                    if *has_spread {
                        spread_push_defs.insert(def_loc);
                    } else {
                        push_args_by_def
                            .entry(def_loc)
                            .or_default()
                            .extend(args.iter().cloned());
                    }
                }
            }
        }
        for write_loc in index
            .index_writes
            .iter()
            .chain(index.ident_reassignments.iter())
        {
            if let Some(def_loc) = resolve_def_loc(&scope_info, write_loc) {
                tuple_mutated_defs.insert(def_loc.dupe());
                array_mutated_defs.insert(def_loc.dupe());
                non_push_mutated_defs.insert(def_loc);
            }
        }
        for write_loc in &index.self_chain_reassignments {
            if let Some(def_loc) = resolve_def_loc(&scope_info, write_loc) {
                tuple_mutated_defs.insert(def_loc);
            }
        }

        let mut blamed_defs: BTreeMap<Loc, TargetKind> = BTreeMap::new();
        let mut blamed_fns: BTreeSet<Loc> = BTreeSet::new();
        let mut destructured_fns: HashSet<Loc> = HashSet::new();
        let mut tuple_proven_defs: HashSet<Loc> = HashSet::new();
        let mut spread_proven_defs: HashSet<Loc> = HashSet::new();
        let mut tuple_proven_fns: HashSet<Loc> = HashSet::new();
        let mut blamed_call_locs: HashSet<Loc> = HashSet::new();

        // 1. Direct error locations on identifier uses -> blame their variable / function declaration.
        for eloc in &err_locs {
            if let Some(def_loc) = resolve_def_loc(&scope_info, eloc) {
                blamed_defs
                    .entry(def_loc.dupe())
                    .and_modify(|k| *k = k.merge(TargetKind::Any))
                    .or_insert(TargetKind::Any);
                if let Some(fn_loc) = index.named_fn_defs.get(&def_loc) {
                    blamed_fns.insert(fn_loc.dupe());
                }
            }
        }

        // 1b. Propagate blame from blamed object-literal / `useMemo(() => ({ a, b }))` vars to
        //     identifier values stored in their properties (e.g. `const ctx = { openAsks, commitments }`).
        let mut extra_blamed_defs: Vec<Loc> = Vec::new();
        for def_loc in blamed_defs.keys() {
            let Some(vinfo) = index.ident_var_decls.get(def_loc) else {
                continue;
            };
            let Some(init) = &vinfo.init else {
                continue;
            };
            let mut obj_idents = Vec::new();
            match &**init {
                ExpressionInner::Object { .. } => {
                    collect_object_ident_locs(init, &mut obj_idents, 0);
                }
                ExpressionInner::Call { inner, .. } => {
                    if let Some(expression::ExpressionOrSpread::Expression(cb)) =
                        inner.arguments.arguments.first()
                        && let ExpressionInner::ArrowFunction { inner: f, .. }
                        | ExpressionInner::Function { inner: f, .. } = &**cb
                    {
                        match &f.body {
                            function::Body::BodyExpression(ret) => {
                                if matches!(&**ret, ExpressionInner::Object { .. }) {
                                    collect_object_ident_locs(ret, &mut obj_idents, 0);
                                }
                            }
                            function::Body::BodyBlock((_, block)) => {
                                let mut rets = Vec::new();
                                let mut _has_bare_return = false;
                                for s in block.body.iter() {
                                    collect_return_exprs(s, &mut rets, &mut _has_bare_return);
                                }
                                for ret in &rets {
                                    if matches!(&**ret, ExpressionInner::Object { .. }) {
                                        collect_object_ident_locs(ret, &mut obj_idents, 0);
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            for iloc in obj_idents {
                if let Some(field_def) = resolve_def_loc(&scope_info, &iloc) {
                    extra_blamed_defs.push(field_def);
                }
            }
        }
        for field_def in extra_blamed_defs {
            blamed_defs
                .entry(field_def)
                .and_modify(|k| *k = k.merge(TargetKind::Any))
                .or_insert(TargetKind::Any);
        }

        // 2. Direct `ENonLitArrayToTuple` (`invalid-tuple-arity`) sites.
        let mut handled_outer_arrays: HashSet<Loc> = HashSet::new();
        for lower_loc in &non_lit_tuple_locs {
            if index.cast_expr_locs.contains(lower_loc) {
                continue;
            }
            if let Some(outer_loc) = index.inner_to_outer_array.get(lower_loc) {
                if handled_outer_arrays.insert(outer_loc.dupe())
                    && !index.cast_expr_locs.contains(outer_loc)
                    && let Some(outer_expr) = index.array_exprs.get(outer_loc)
                {
                    if let Some(def_loc) = index.init_loc_to_var_def.get(outer_loc) {
                        if array_mutated_defs.contains(def_loc) {
                            continue;
                        }
                        if let Some(vinfo) = index.ident_var_decls.get(def_loc)
                            && !vinfo.is_annotated
                        {
                            tuple_proven_defs.insert(def_loc.dupe());
                            blamed_defs
                                .entry(def_loc.dupe())
                                .and_modify(|k| *k = k.merge(TargetKind::ArrayOfTuples))
                                .or_insert(TargetKind::ArrayOfTuples);
                            continue;
                        }
                    }
                    if let Some(arr_ty) =
                        self.infer_array_of_tuples(outer_expr, preserve_literals, true, true)
                    {
                        self.expr_casts.insert(outer_loc.dupe(), arr_ty);
                    }
                }
                continue;
            }
            if let Some(arr_expr) = index.array_exprs.get(lower_loc) {
                if let Some(def_loc) = index.init_loc_to_var_def.get(lower_loc) {
                    let is_arr_of_arr = all_elements_are_arrays(arr_expr);
                    if (is_arr_of_arr && array_mutated_defs.contains(def_loc))
                        || (!is_arr_of_arr && tuple_mutated_defs.contains(def_loc))
                    {
                        continue;
                    }
                    if let Some(vinfo) = index.ident_var_decls.get(def_loc)
                        && !vinfo.is_annotated
                    {
                        tuple_proven_defs.insert(def_loc.dupe());
                        blamed_defs
                            .entry(def_loc.dupe())
                            .and_modify(|k| *k = k.merge(TargetKind::Any))
                            .or_insert(TargetKind::Any);
                        continue;
                    }
                }
                if is_empty_array_expr(arr_expr) {
                    self.expr_casts
                        .insert(lower_loc.dupe(), mk_tuple_ty(Vec::new()));
                } else if all_elements_are_arrays(arr_expr) {
                    if let Some(arr_ty) =
                        self.infer_array_of_tuples(arr_expr, preserve_literals, true, true)
                    {
                        self.expr_casts.insert(lower_loc.dupe(), arr_ty);
                    }
                } else if let Some(slots) = self.infer_tuple_slots_inner(
                    std::slice::from_ref(arr_expr),
                    None,
                    preserve_literals,
                    0,
                    true,
                ) {
                    self.expr_casts.insert(lower_loc.dupe(), mk_tuple_ty(slots));
                }
            } else if let Some(def_loc) = resolve_def_loc(&scope_info, lower_loc) {
                tuple_proven_defs.insert(def_loc.dupe());
                blamed_defs
                    .entry(def_loc)
                    .and_modify(|k| *k = k.merge(TargetKind::Any))
                    .or_insert(TargetKind::Any);
            }
        }

        // 3. Array destructuring `const [s, n] = expr`.
        for (ploc, len, binding_locs, init) in &index.destruct_decls {
            let blamed = binding_locs.iter().any(|bl| blamed_defs.contains_key(bl))
                || err_locs
                    .iter()
                    .any(|el| ploc.contains(el) || init.loc().contains(el));
            if !blamed {
                continue;
            }
            // Trace `const [a, b] = values ?? [...]` or `const [a, b] = helper(...) ?? [...]`.
            if let ExpressionInner::Logical { inner: log, .. } = &**init
                && matches!(
                    log.operator,
                    expression::LogicalOperator::NullishCoalesce | expression::LogicalOperator::Or
                )
            {
                match &*log.left {
                    ExpressionInner::Identifier { inner: lid, .. } => {
                        if let Some(def_loc) = resolve_def_loc(&scope_info, &lid.loc) {
                            blamed_defs
                                .entry(def_loc.dupe())
                                .and_modify(|k| *k = k.merge(TargetKind::SingleTuple(*len)))
                                .or_insert(TargetKind::SingleTuple(*len));
                            if let Some(vinfo) = index.ident_var_decls.get(&def_loc)
                                && let Some(vinit) = &vinfo.init
                                && let ExpressionInner::Call { loc: cloc, .. } = &**vinit
                            {
                                blamed_call_locs.insert(cloc.dupe());
                            }
                        }
                    }
                    ExpressionInner::Call { loc: cloc, inner } => {
                        blamed_call_locs.insert(cloc.dupe());
                        if let ExpressionInner::Identifier { inner: cid, .. } = &*inner.callee
                            && let Some(def_loc) = resolve_def_loc(&scope_info, &cid.loc)
                        {
                            if let Some(fn_loc) = index.named_fn_defs.get(&def_loc) {
                                blamed_fns.insert(fn_loc.dupe());
                            } else if let Some(vinfo) = index.ident_var_decls.get(&def_loc)
                                && let Some(fn_expr) = &vinfo.init
                                && index.unannotated_fns.contains_key(fn_expr.loc())
                            {
                                blamed_fns.insert(fn_expr.loc().dupe());
                            }
                        }
                    }
                    _ => {}
                }
            }

            let mut branches = Vec::new();
            let mut has_null = false;
            let mut has_undefined = false;
            if collect_array_branches(init, &mut branches, &mut has_null, &mut has_undefined)
                && !branches.is_empty()
                && !branches.iter().all(all_elements_are_arrays)
            {
                // For pure value-reference tuples like `[EPSComplianceCalculatorConfig.COLORS, ...]`
                // or `[r?.renderSession, r?.fonts, r?.toneCurves]`, `as const` avoids `No matching
                // export` / `Large type added` errors and preserves exact member types directly.
                if branches
                    .iter()
                    .all(|b| is_as_const_safe_tuple(b) && !index.cast_expr_locs.contains(b.loc()))
                {
                    for b in branches {
                        self.expr_as_const.insert(b.loc().dupe());
                    }
                    continue;
                }
                if !has_null
                    && !has_undefined
                    && let Some(slots) =
                        self.infer_tuple_slots(&branches, Some(*len), preserve_literals)
                    && tuple_is_heterogeneous(&slots)
                {
                    self.pattern_annots
                        .insert(ploc.dupe(), mk_readonly_tuple_ty(slots));
                    continue;
                }
            }
            if let ExpressionInner::Identifier { inner, .. } = &**init
                && let Some(def_loc) = resolve_def_loc(&scope_info, &inner.loc)
            {
                blamed_defs
                    .entry(def_loc.dupe())
                    .and_modify(|k| *k = k.merge(TargetKind::SingleTuple(*len)))
                    .or_insert(TargetKind::SingleTuple(*len));
                if let Some(vinfo) = index.ident_var_decls.get(&def_loc)
                    && let Some(vinit) = &vinfo.init
                    && let ExpressionInner::Call { loc: cloc, .. } = &**vinit
                {
                    blamed_call_locs.insert(cloc.dupe());
                }
                continue;
            }
            // Unwrap `await fn(...)` when destructured (`const [session, msg] = await sendAndReceive(...)`).
            let call_expr = match &**init {
                ExpressionInner::Unary { inner, .. }
                    if matches!(inner.operator, expression::UnaryOperator::Await) =>
                {
                    &inner.argument
                }
                _ => init,
            };
            if let ExpressionInner::Call { loc: cloc, inner } = &**call_expr {
                blamed_call_locs.insert(cloc.dupe());
                for arg in inner.arguments.arguments.iter() {
                    if let expression::ExpressionOrSpread::Expression(cb) = arg
                        && let Some(finfo) = index.unannotated_fns.get(cb.loc())
                        && fn_returns_tuple_of_len(finfo, *len)
                    {
                        blamed_fns.insert(cb.loc().dupe());
                        destructured_fns.insert(cb.loc().dupe());
                    }
                }
                if let ExpressionInner::Identifier { inner: cid, .. } = &*inner.callee {
                    if let Some(def_loc) = resolve_def_loc(&scope_info, &cid.loc) {
                        if let Some(fn_loc) = index.named_fn_defs.get(&def_loc) {
                            blamed_fns.insert(fn_loc.dupe());
                            destructured_fns.insert(fn_loc.dupe());
                        } else if let Some(vinfo) = index.ident_var_decls.get(&def_loc)
                            && let Some(fn_expr) = &vinfo.init
                            && index.unannotated_fns.contains_key(fn_expr.loc())
                        {
                            blamed_fns.insert(fn_expr.loc().dupe());
                            destructured_fns.insert(fn_expr.loc().dupe());
                        }
                    }
                } else if matches!(
                    &*inner.callee,
                    ExpressionInner::ArrowFunction { .. } | ExpressionInner::Function { .. }
                ) && index.unannotated_fns.contains_key(inner.callee.loc())
                {
                    blamed_fns.insert(inner.callee.loc().dupe());
                    destructured_fns.insert(inner.callee.loc().dupe());
                }
            }
        }

        // 4. `for (const [k, v] of cases)` and two-step `for (const row of rows)`.
        for loop_info in &index.for_of_loops {
            let has_err = loop_info
                .binding_locs
                .iter()
                .any(|bl| blamed_defs.contains_key(bl))
                || err_locs.iter().any(|el| {
                    loop_info.pat_loc.contains(el)
                        || loop_info.right.loc().contains(el)
                        || loop_info.body_loc.contains(el)
                });
            if !has_err {
                continue;
            }
            let root = unwrap_array_method_chain(loop_info.right.dupe());
            if let ExpressionInner::Identifier { inner, .. } = &*root
                && let Some(def_loc) = resolve_def_loc(&scope_info, &inner.loc)
            {
                if let Some(vinfo) = index.ident_var_decls.get(&def_loc)
                    && let Some(vinit) = &vinfo.init
                    && let Some(cb_loc) = extract_producing_callback_loc(vinit)
                    && index.unannotated_fns.contains_key(&cb_loc)
                {
                    blamed_fns.insert(cb_loc);
                } else {
                    blamed_defs
                        .entry(def_loc)
                        .and_modify(|k| *k = k.merge(TargetKind::ArrayOfTuples))
                        .or_insert(TargetKind::ArrayOfTuples);
                }
            } else if loop_info.is_array_pat
                && let ExpressionInner::Array { .. } = &*root
                && !index.cast_expr_locs.contains(root.loc())
                && let Some(arr_ty) =
                    self.infer_array_of_tuples(&root, preserve_literals, false, true)
            {
                self.expr_casts.insert(root.loc().dupe(), arr_ty);
            } else {
                collect_transitive_producing_callbacks(
                    &root,
                    &scope_info,
                    &index,
                    &mut blamed_fns,
                    0,
                );
            }
        }

        // 5. Call spreads `fn(...args)` — spreading into positional parameters proves tuple intent
        //    even for homogeneous arrays (e.g. `const nullMiddle = [null, null, ...]`) and spread
        //    IIFEs / local helpers (`...((...) => [...])()`).
        for (arg_expr, call_loc) in &index.spread_args {
            if !err_locs.iter().any(|el| call_loc.contains(el)) {
                continue;
            }
            match &**arg_expr {
                ExpressionInner::Identifier { inner, .. } => {
                    if let Some(def_loc) = resolve_def_loc(&scope_info, &inner.loc) {
                        tuple_proven_defs.insert(def_loc.dupe());
                        spread_proven_defs.insert(def_loc.dupe());
                        blamed_defs
                            .entry(def_loc)
                            .and_modify(|k| *k = k.merge(TargetKind::Any))
                            .or_insert(TargetKind::Any);
                    }
                }
                ExpressionInner::Call { inner, .. } => {
                    if matches!(
                        &*inner.callee,
                        ExpressionInner::ArrowFunction { .. } | ExpressionInner::Function { .. }
                    ) && index.unannotated_fns.contains_key(inner.callee.loc())
                    {
                        blamed_fns.insert(inner.callee.loc().dupe());
                        tuple_proven_fns.insert(inner.callee.loc().dupe());
                    } else if let ExpressionInner::Identifier { inner: cid, .. } = &*inner.callee
                        && let Some(def_loc) = resolve_def_loc(&scope_info, &cid.loc)
                    {
                        if let Some(fn_loc) = index.named_fn_defs.get(&def_loc) {
                            blamed_fns.insert(fn_loc.dupe());
                            tuple_proven_fns.insert(fn_loc.dupe());
                        } else if let Some(vinfo) = index.ident_var_decls.get(&def_loc)
                            && let Some(fn_expr) = &vinfo.init
                            && index.unannotated_fns.contains_key(fn_expr.loc())
                        {
                            blamed_fns.insert(fn_expr.loc().dupe());
                            tuple_proven_fns.insert(fn_expr.loc().dupe());
                        }
                    }
                }
                ExpressionInner::Array { .. }
                    if !index.cast_expr_locs.contains(arg_expr.loc())
                        && let Some(slots) = self.infer_tuple_slots_inner(
                            std::slice::from_ref(arg_expr),
                            None,
                            preserve_literals,
                            0,
                            false,
                        ) =>
                {
                    self.expr_casts
                        .insert(arg_expr.loc().dupe(), mk_tuple_ty(slots));
                }
                _ => {}
            }
        }

        // 6. JSX elements with errors.
        for jsx in &index.jsx_elements {
            if err_locs.iter().any(|el| jsx.loc.contains(el)) {
                for iloc in &jsx.prop_ident_locs {
                    if let Some(def_loc) = resolve_def_loc(&scope_info, iloc) {
                        blamed_defs
                            .entry(def_loc)
                            .and_modify(|k| *k = k.merge(TargetKind::ArrayOfTuples))
                            .or_insert(TargetKind::ArrayOfTuples);
                    }
                }
                for cloc in &jsx.prop_call_locs {
                    blamed_call_locs.insert(cloc.dupe());
                }
            }
        }

        // 7. Chained `.map`/`.filter`/`.sort`/`.forEach`/`.flatMap` calls.
        let mut casted_receiver_calls: HashSet<Loc> = HashSet::new();
        for (obj, method, call_loc) in &index.chained_calls {
            if !ITERATING_ARRAY_METHODS.contains(&method.as_str()) {
                continue;
            }
            let call_blamed = err_locs.iter().any(|el| call_loc.contains(el))
                || blamed_call_locs.contains(call_loc)
                || index
                    .init_loc_to_var_def
                    .get(call_loc)
                    .is_some_and(|d| blamed_defs.contains_key(d));
            if !call_blamed {
                continue;
            }
            let root = unwrap_array_method_chain(obj.dupe());
            if let ExpressionInner::Array { .. } = &*root {
                if !index.cast_expr_locs.contains(root.loc())
                    && let Some(arr_ty) =
                        self.infer_array_of_tuples(&root, preserve_literals, false, true)
                {
                    self.expr_casts.insert(root.loc().dupe(), arr_ty);
                    casted_receiver_calls.insert(call_loc.dupe());
                }
            } else if let ExpressionInner::Conditional { inner: cond, .. } = &*root {
                let mut fixed_branch = false;
                for br in [&cond.consequent, &cond.alternate] {
                    if let ExpressionInner::Array { .. } = &**br
                        && all_elements_are_arrays(br)
                        && !index.cast_expr_locs.contains(br.loc())
                        && let Some(arr_ty) =
                            self.infer_array_of_tuples(br, preserve_literals, false, true)
                    {
                        self.expr_casts.insert(br.loc().dupe(), arr_ty);
                        fixed_branch = true;
                    }
                }
                if fixed_branch {
                    casted_receiver_calls.insert(call_loc.dupe());
                }
            } else if let ExpressionInner::Identifier { inner, .. } = &*root
                && let Some(def_loc) = resolve_def_loc(&scope_info, &inner.loc)
            {
                if let Some(vinfo) = index.ident_var_decls.get(&def_loc)
                    && let Some(vinit) = &vinfo.init
                    && let Some(cb_loc) = extract_producing_callback_loc(vinit)
                    && index.unannotated_fns.contains_key(&cb_loc)
                {
                    blamed_fns.insert(cb_loc);
                } else {
                    blamed_defs
                        .entry(def_loc)
                        .and_modify(|k| *k = k.merge(TargetKind::ArrayOfTuples))
                        .or_insert(TargetKind::ArrayOfTuples);
                }
            } else {
                collect_transitive_producing_callbacks(
                    &root,
                    &scope_info,
                    &index,
                    &mut blamed_fns,
                    0,
                );
            }
        }

        // 8. Blamed calls (including `compactMap(getFoo(), cb)` transitive callback tracing,
        //    `computed(cb, [g1, g2])`, `useContactValues(id, [g1, g2])`, `AdsLoadObjectUtils.all([a, b])`).
        for call in &index.all_calls {
            let call_blamed = blamed_call_locs.contains(&call.loc)
                || err_locs.iter().any(|el| call.loc.contains(el))
                || index
                    .init_loc_to_var_def
                    .get(&call.loc)
                    .is_some_and(|d| blamed_defs.contains_key(d));
            if !call_blamed {
                continue;
            }
            if let ExpressionInner::Identifier { inner: cid, .. } = &*call.callee {
                if let Some(def_loc) = resolve_def_loc(&scope_info, &cid.loc) {
                    if let Some(fn_loc) = index.named_fn_defs.get(&def_loc) {
                        blamed_fns.insert(fn_loc.dupe());
                    } else if let Some(vinfo) = index.ident_var_decls.get(&def_loc)
                        && let Some(fn_expr) = &vinfo.init
                        && index.unannotated_fns.contains_key(fn_expr.loc())
                    {
                        blamed_fns.insert(fn_expr.loc().dupe());
                    }
                }
                if matches!(cid.name.as_str(), "compactMap" | "filterMap" | "flatMap") {
                    let mut upstream = BTreeSet::new();
                    if let Some(input_arg) = call.args.first() {
                        collect_transitive_producing_callbacks(
                            input_arg,
                            &scope_info,
                            &index,
                            &mut upstream,
                            0,
                        );
                    }
                    if !upstream.is_empty() {
                        blamed_fns.extend(upstream);
                    } else if let Some(cb) = call.args.get(1)
                        && index.unannotated_fns.contains_key(cb.loc())
                    {
                        blamed_fns.insert(cb.loc().dupe());
                    }
                }
            }
            let is_mutating_method = matches!(
                &*call.callee,
                ExpressionInner::Member { inner: mem, .. }
                    if matches!(
                        &mem.property,
                        expression::member::Property::PropertyIdentifier(p)
                            if TUPLE_MUTATING_METHODS.contains(&p.name.as_str())
                    )
            );
            if is_mutating_method || is_react_deps_hook_callee(&call.callee) {
                continue;
            }
            for arg in &call.args {
                if index.cast_expr_locs.contains(arg.loc())
                    || self.expr_casts.contains_key(arg.loc())
                    || self.expr_as_const.contains(arg.loc())
                {
                    continue;
                }
                if let ExpressionInner::Array { .. } = &**arg {
                    if all_elements_are_arrays(arg) {
                        if let Some(arr_ty) =
                            self.infer_array_of_tuples(arg, preserve_literals, false, true)
                        {
                            self.expr_casts.insert(arg.loc().dupe(), arr_ty);
                        }
                    } else if !call.has_explicit_targs
                        && !call.has_annotated_tuple_callback
                        && is_as_const_safe_tuple(arg)
                        && (fixed_array_elements(arg).is_some_and(|els| els.len() >= 2)
                            || blamed_call_locs.contains(&call.loc)
                            || call.args.iter().any(|other| {
                                matches!(
                                    &**other,
                                    ExpressionInner::ArrowFunction { .. }
                                        | ExpressionInner::Function { .. }
                                )
                            }))
                    {
                        // Only emit `as const` when the call has no explicit mutable-tuple targs
                        // or annotated mutable-tuple callback params, and for 1-element arrays only
                        // when paired with a destructuring or callback (avoids breaking mutable
                        // 1-tuple setters like `onChange([v])`).
                        self.expr_as_const.insert(arg.loc().dupe());
                    } else if let Some(slots) = self.infer_tuple_slots_inner(
                        std::slice::from_ref(arg),
                        None,
                        preserve_literals,
                        0,
                        false,
                    ) && tuple_is_heterogeneous(&slots)
                    {
                        self.expr_casts.insert(arg.loc().dupe(), mk_tuple_ty(slots));
                    }
                } else {
                    let mut obj_idents = Vec::new();
                    collect_object_ident_locs(arg, &mut obj_idents, 0);
                    for iloc in obj_idents {
                        if let Some(def_loc) = resolve_def_loc(&scope_info, &iloc)
                            && !array_mutated_defs.contains(&def_loc)
                            && let Some(vinfo) = index.ident_var_decls.get(&def_loc)
                            && !vinfo.is_annotated
                            && vinfo
                                .init
                                .as_ref()
                                .is_some_and(|i| matches!(&**i, ExpressionInner::Array { .. }))
                        {
                            blamed_defs
                                .entry(def_loc)
                                .and_modify(|k| *k = k.merge(TargetKind::Any))
                                .or_insert(TargetKind::Any);
                        }
                    }
                }
            }
        }
        for (new_loc, args) in &index.new_calls {
            let new_blamed = err_locs.iter().any(|el| new_loc.contains(el))
                || index
                    .init_loc_to_var_def
                    .get(new_loc)
                    .is_some_and(|d| blamed_defs.contains_key(d));
            if !new_blamed {
                continue;
            }
            for arg in args {
                if let ExpressionInner::Array { .. } = &**arg
                    && !index.cast_expr_locs.contains(arg.loc())
                    && !self.expr_casts.contains_key(arg.loc())
                    && all_elements_are_arrays(arg)
                    && let Some(arr_ty) =
                        self.infer_array_of_tuples(arg, preserve_literals, true, true)
                {
                    self.expr_casts.insert(arg.loc().dupe(), arr_ty);
                } else if let ExpressionInner::Identifier { inner: aid, .. } = &**arg
                    && let Some(def_loc) = resolve_def_loc(&scope_info, &aid.loc)
                {
                    blamed_defs
                        .entry(def_loc)
                        .and_modify(|k| *k = k.merge(TargetKind::ArrayOfTuples))
                        .or_insert(TargetKind::ArrayOfTuples);
                } else {
                    collect_transitive_producing_callbacks(
                        arg,
                        &scope_info,
                        &index,
                        &mut blamed_fns,
                        0,
                    );
                }
            }
        }

        // 9. Plan return-type annotations for blamed unannotated functions/hooks/callbacks
        //    (including transitive inner callbacks and async functions).
        let mut extra_fns: BTreeSet<Loc> = BTreeSet::new();
        for fn_loc in &blamed_fns {
            if let Some(finfo) = index.unannotated_fns.get(fn_loc) {
                for ret in &finfo.return_exprs {
                    collect_transitive_producing_callbacks(
                        ret,
                        &scope_info,
                        &index,
                        &mut extra_fns,
                        0,
                    );
                }
            }
        }
        blamed_fns.extend(extra_fns);

        let inner_edit_locs: Vec<Loc> = blamed_fns
            .iter()
            .chain(self.pattern_annots.keys())
            .chain(self.expr_casts.keys())
            .chain(self.expr_as_const.iter())
            .duped()
            .collect();
        for fn_loc in &blamed_fns {
            if casted_receiver_calls.iter().any(|cl| cl.contains(fn_loc)) {
                continue;
            }
            if inner_edit_locs
                .iter()
                .any(|inner| fn_loc.contains(inner) && fn_loc != inner)
            {
                continue;
            }
            let allow_non_hetero = tuple_proven_fns.contains(fn_loc);
            let can_fallback_as_const = destructured_fns.contains(fn_loc);
            if let Some(finfo) = index.unannotated_fns.get(fn_loc) {
                if finfo.is_async {
                    if !self.fallback_fn_returns_as_const(finfo, &index.cast_expr_locs) {
                        for ret in &finfo.return_exprs {
                            let mut branches = Vec::new();
                            let mut hn = false;
                            let mut hu = false;
                            if collect_array_branches(ret, &mut branches, &mut hn, &mut hu) {
                                for b in branches {
                                    if !index.cast_expr_locs.contains(b.loc())
                                        && let Some(slots) = self.infer_tuple_slots(
                                            std::slice::from_ref(&b),
                                            None,
                                            preserve_literals,
                                        )
                                        && (allow_non_hetero || tuple_is_heterogeneous(&slots))
                                    {
                                        self.expr_casts.insert(b.loc().dupe(), mk_tuple_ty(slots));
                                    }
                                }
                            }
                        }
                    }
                } else if let Some(ret_ty) =
                    self.infer_fn_return_ty(finfo, preserve_literals, allow_non_hetero)
                {
                    self.fn_return_annots.insert(fn_loc.dupe(), ret_ty);
                } else if can_fallback_as_const {
                    self.fallback_fn_returns_as_const(finfo, &index.cast_expr_locs);
                }
            }
        }

        // 10. Plan variable annotations for blamed variable declarations (and blamed push accumulators).
        for (def_loc, pushed) in &push_args_by_def {
            if !blamed_defs.contains_key(def_loc)
                || non_push_mutated_defs.contains(def_loc)
                || spread_push_defs.contains(def_loc)
            {
                continue;
            }
            if let Some(vinfo) = index.ident_var_decls.get(def_loc)
                && !vinfo.is_annotated
                && let Some(slots) = self.infer_tuple_slots(pushed, None, preserve_literals)
                && (tuple_is_heterogeneous(&slots) || tuple_proven_defs.contains(def_loc))
            {
                self.var_annots
                    .insert(def_loc.dupe(), mk_array_ty(mk_tuple_ty(slots)));
            }
        }
        for (def_loc, kind) in blamed_defs {
            if self.var_annots.contains_key(&def_loc) {
                continue;
            }
            let Some(vinfo) = index.ident_var_decls.get(&def_loc) else {
                continue;
            };
            if vinfo.is_annotated {
                continue;
            }
            let Some(init) = &vinfo.init else {
                continue;
            };
            if index.cast_expr_locs.contains(init.loc())
                || self.expr_casts.contains_key(init.loc())
                || self.expr_as_const.contains(init.loc())
            {
                continue;
            }
            let allow_non_hetero = tuple_proven_defs.contains(&def_loc);
            let is_arr_of_arr = all_elements_are_arrays(init);
            // `.sort()` / `.reverse()` are valid on `Array<[A, B]>`, so only block `ArrayOfTuples`
            // on length/content mutations; still block 1D tuples on any tuple mutation.
            let is_mutated = match kind {
                TargetKind::ArrayOfTuples => array_mutated_defs.contains(&def_loc),
                TargetKind::Any if is_arr_of_arr => array_mutated_defs.contains(&def_loc),
                _ => tuple_mutated_defs.contains(&def_loc),
            };
            if is_mutated {
                continue;
            }
            let ty_opt = match kind {
                TargetKind::ArrayOfTuples => {
                    self.infer_array_of_tuples(init, preserve_literals, allow_non_hetero, false)
                }
                TargetKind::SingleTuple(n) => {
                    let mut branches = Vec::new();
                    let mut has_null = false;
                    let mut has_undefined = false;
                    if collect_array_branches(
                        init,
                        &mut branches,
                        &mut has_null,
                        &mut has_undefined,
                    ) && !branches.is_empty()
                        && !branches.iter().all(all_elements_are_arrays)
                    {
                        self.infer_tuple_slots_inner(
                            &branches,
                            Some(n),
                            preserve_literals,
                            0,
                            allow_non_hetero,
                        )
                        .filter(|s| allow_non_hetero || tuple_is_heterogeneous(s))
                        .map(|s| wrap_nullable_ty(mk_tuple_ty(s), has_null, has_undefined))
                    } else {
                        None
                    }
                }
                TargetKind::Any => {
                    if is_arr_of_arr {
                        self.infer_array_of_tuples(init, preserve_literals, allow_non_hetero, false)
                    } else {
                        let mut branches = Vec::new();
                        let mut has_null = false;
                        let mut has_undefined = false;
                        if collect_array_branches(
                            init,
                            &mut branches,
                            &mut has_null,
                            &mut has_undefined,
                        ) && !branches.is_empty()
                        {
                            self.infer_tuple_slots_inner(
                                &branches,
                                None,
                                preserve_literals,
                                0,
                                allow_non_hetero,
                            )
                            .filter(|s| allow_non_hetero || tuple_is_heterogeneous(s))
                            .map(|s| wrap_nullable_ty(mk_tuple_ty(s), has_null, has_undefined))
                        } else {
                            None
                        }
                    }
                }
            };
            if let Some(ty) = ty_opt {
                self.var_annots.insert(def_loc, ty);
            } else if spread_proven_defs.contains(&def_loc)
                && !is_arr_of_arr
                && expr_contains_no_obj_or_arr_lit(init)
            {
                // Call-spread fixture whose element types exceed `max_type_size` or fail import:
                // `as const` preserves exact positional element types for `fn(...args)`.
                self.expr_as_const.insert(init.loc().dupe());
            }
        }

        if self.var_annots.is_empty()
            && self.pattern_annots.is_empty()
            && self.expr_casts.is_empty()
            && self.expr_as_const.is_empty()
            && self.fn_return_annots.is_empty()
        {
            return prog;
        }

        self.mapper.initialize_program_state(&prog);
        let prog_ = self.map_program(&prog);
        self.mapper.finalize_program(&prog, prog_, UnitStats)
    }
}

impl<'ast, 'a, 'cx> AstVisitor<'ast, Loc> for AnnotateArrayTuplesMapper<'a, 'cx> {
    fn normalize_loc(loc: &'ast Loc) -> &'ast Loc {
        loc
    }
    fn normalize_type(type_: &'ast Loc) -> &'ast Loc {
        type_
    }

    fn map_variable_declarator(
        &mut self,
        kind: ast::VariableKind,
        decl: &'ast statement::variable::Declarator<Loc, Loc>,
    ) -> statement::variable::Declarator<Loc, Loc> {
        let mut decl = ast_visitor::map_variable_declarator_default(self, kind, decl);
        match &decl.id {
            Pattern::Identifier { loc, inner }
                if matches!(inner.annot, types::AnnotationOrHint::Missing(_)) =>
            {
                if let Some(ty) = self.var_annots.get(&inner.name.loc).duped()
                    && let Ok(annot) = self.mapper.annotate_node(
                        inner.name.loc.dupe(),
                        TyOrTypeAst::Ty_(ty),
                        types::AnnotationOrHint::Available,
                    )
                {
                    decl.id = Pattern::Identifier {
                        loc: loc.dupe(),
                        inner: Arc::new(pattern::Identifier {
                            annot,
                            ..(**inner).clone()
                        }),
                    };
                }
            }
            Pattern::Array { loc, inner }
                if matches!(inner.annot, types::AnnotationOrHint::Missing(_)) =>
            {
                if let Some(ty) = self.pattern_annots.get(loc).duped()
                    && let Ok(annot) = self.mapper.annotate_node(
                        loc.dupe(),
                        TyOrTypeAst::Ty_(ty),
                        types::AnnotationOrHint::Available,
                    )
                {
                    decl.id = Pattern::Array {
                        loc: loc.dupe(),
                        inner: Arc::new(pattern::Array {
                            annot,
                            ..(**inner).clone()
                        }),
                    };
                }
            }
            _ => {}
        }
        decl
    }

    fn map_expression(&mut self, expr: &'ast Expression<Loc, Loc>) -> Expression<Loc, Loc> {
        let loc = expr.loc().dupe();
        let mapped = ast_visitor::map_expression_default(self, expr);
        if let Some(ty) = self.expr_casts.get(&loc).duped()
            && let Ok(casted) =
                self.mapper
                    .annotate_expr(loc.dupe(), mapped.dupe(), TyOrTypeAst::Ty_(ty))
        {
            return casted;
        }
        if self.expr_as_const.contains(&loc) {
            self.mapper
                .added_annotations_locmap
                .insert(loc.dupe(), Some(1));
            // Lift trailing comments off an array literal onto `AsConstExpression` so a trailing
            // `// ...` line comment never inserts a newline before `as const` (syntax error).
            let (inner_expr, lifted_comments) = match &*mapped {
                ExpressionInner::Array {
                    loc: aloc,
                    inner: arr,
                } => {
                    if let Some(syn) = &arr.comments
                        && !syn.trailing.is_empty()
                    {
                        let trailing = syn.trailing.clone();
                        let stripped = if syn.leading.is_empty() && syn.internal.is_empty() {
                            None
                        } else {
                            Some(ast::Syntax {
                                leading: syn.leading.clone(),
                                trailing: Arc::from([]),
                                internal: syn.internal.clone(),
                            })
                        };
                        let new_arr = Expression::new(ExpressionInner::Array {
                            loc: aloc.dupe(),
                            inner: Arc::new(expression::Array {
                                comments: stripped,
                                ..(**arr).clone()
                            }),
                        });
                        let outer_comments = Some(ast::Syntax {
                            leading: Arc::from([]),
                            trailing,
                            internal: (),
                        });
                        (new_arr, outer_comments)
                    } else {
                        (mapped, None)
                    }
                }
                _ => (mapped, None),
            };
            return Expression::new(ExpressionInner::AsConstExpression {
                loc: Loc::none(),
                inner: Arc::new(expression::AsConstExpression {
                    expression: inner_expr,
                    comments: lifted_comments,
                }),
            });
        }
        mapped
    }

    fn map_arrow_function(
        &mut self,
        loc: &'ast Loc,
        func: &'ast function::Function<Loc, Loc>,
    ) -> function::Function<Loc, Loc> {
        let mut mapped = ast_visitor::map_arrow_function_default(self, loc, func);
        if matches!(mapped.return_, function::ReturnAnnot::Missing(_))
            && let Some(ty) = self.fn_return_annots.get(loc).duped()
            && let Ok(return_) = self.mapper.annotate_node(
                loc.dupe(),
                TyOrTypeAst::Ty_(ty),
                function::ReturnAnnot::Available,
            )
        {
            mapped.return_ = return_;
        }
        mapped
    }

    fn map_function_expression(
        &mut self,
        loc: &'ast Loc,
        func: &'ast function::Function<Loc, Loc>,
    ) -> function::Function<Loc, Loc> {
        let mut mapped = ast_visitor::map_function_expression_default(self, loc, func);
        if matches!(mapped.return_, function::ReturnAnnot::Missing(_))
            && let Some(ty) = self.fn_return_annots.get(loc).duped()
            && let Ok(return_) = self.mapper.annotate_node(
                loc.dupe(),
                TyOrTypeAst::Ty_(ty),
                function::ReturnAnnot::Available,
            )
        {
            mapped.return_ = return_;
        }
        mapped
    }

    fn map_function_declaration(
        &mut self,
        loc: &'ast Loc,
        func: &'ast function::Function<Loc, Loc>,
    ) -> function::Function<Loc, Loc> {
        let mut mapped = ast_visitor::map_function_declaration_default(self, loc, func);
        if matches!(mapped.return_, function::ReturnAnnot::Missing(_))
            && let Some(ty) = self.fn_return_annots.get(loc).duped()
            && let Ok(return_) = self.mapper.annotate_node(
                loc.dupe(),
                TyOrTypeAst::Ty_(ty),
                function::ReturnAnnot::Available,
            )
        {
            mapped.return_ = return_;
        }
        mapped
    }

    fn map_class_method(&mut self, meth: &'ast class::Method<Loc, Loc>) -> class::Method<Loc, Loc> {
        let mut mapped = ast_visitor::map_class_method_default(self, meth);
        if matches!(mapped.kind, class::MethodKind::Method)
            && matches!(mapped.value.1.return_, function::ReturnAnnot::Missing(_))
            && let Some(ty) = self.fn_return_annots.get(&mapped.value.0).duped()
            && let Ok(return_) = self.mapper.annotate_node(
                mapped.value.0.dupe(),
                TyOrTypeAst::Ty_(ty),
                function::ReturnAnnot::Available,
            )
        {
            mapped.value.1.return_ = return_;
        }
        mapped
    }
}
