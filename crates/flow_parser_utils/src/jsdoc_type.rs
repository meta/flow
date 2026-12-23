/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::ops::Deref;
use std::sync::Arc;

use dupe::Dupe;
use dupe::OptionDupedExt;
use flow_aloc::ALoc;
use flow_parser::ast::CommentKind;
use flow_parser::ast::Program;
use flow_parser::ast::Syntax;
use flow_parser::ast::class;
use flow_parser::ast::expression;
use flow_parser::ast::expression::Expression;
use flow_parser::ast::expression::ExpressionInner;
use flow_parser::ast::function;
use flow_parser::ast::pattern;
use flow_parser::ast::statement;
use flow_parser::ast::types;
use flow_parser::ast::types::Annotation;
use flow_parser::ast::types::AnnotationOrHint;
use flow_parser::ast::types::Type;
use flow_parser::ast::types::TypeInner;
use flow_parser::ast_visitor;
use flow_parser::ast_visitor::AstVisitor;
use flow_parser::file_key;
use flow_parser::file_key::FileKey;
use flow_parser::jsdoc;
use flow_parser::jsdoc::ParsedType;
use flow_parser::loc::Loc;

mod private {
    use dupe::Dupe;
    use flow_aloc::ALoc;
    use flow_aloc::LocToALocMapper;
    use flow_parser::ast::class;
    use flow_parser::ast::types::Annotation;
    use flow_parser::loc::Loc;
    use flow_parser::polymorphic_ast_mapper;

    pub trait Sealed: Dupe + Sized {
        fn as_concrete_loc(&self) -> Option<&Loc>;
        fn from_annot(annot: Annotation<Loc, Loc>) -> Annotation<Self, Self>;
        fn from_implements(impls: class::Implements<Loc, Loc>) -> class::Implements<Self, Self>;
    }

    impl Sealed for Loc {
        fn as_concrete_loc(&self) -> Option<&Loc> {
            Some(self)
        }

        fn from_annot(annot: Annotation<Loc, Loc>) -> Annotation<Self, Self> {
            annot
        }

        fn from_implements(impls: class::Implements<Loc, Loc>) -> class::Implements<Self, Self> {
            impls
        }
    }

    impl Sealed for ALoc {
        fn as_concrete_loc(&self) -> Option<&Loc> {
            if self.is_keyed() {
                None
            } else {
                Some(self.to_loc_exn())
            }
        }

        fn from_annot(annot: Annotation<Loc, Loc>) -> Annotation<Self, Self> {
            let Ok(mapped) = polymorphic_ast_mapper::type_annotation(&mut LocToALocMapper, &annot);
            mapped
        }

        fn from_implements(impls: class::Implements<Loc, Loc>) -> class::Implements<Self, Self> {
            let Ok(mapped) = polymorphic_ast_mapper::class_implements(&mut LocToALocMapper, &impls);
            mapped
        }
    }
}

pub trait JsdocLoc: private::Sealed {}
impl JsdocLoc for Loc {}
impl JsdocLoc for ALoc {}

pub(crate) fn enabled_for_file(file: &FileKey) -> bool {
    !file.is_lib_file() && !file_key::has_ts_ext(file.as_str())
}

fn loc_contains<M: JsdocLoc>(outer: &M, inner: &M) -> bool {
    match (outer.as_concrete_loc(), inner.as_concrete_loc()) {
        (Some(outer), Some(inner)) => outer.contains(inner),
        _ => false,
    }
}

fn has_type_tag<M: Dupe, T: Dupe>(comments: Option<&Syntax<M, T>>) -> bool {
    comments.is_some_and(|s| jsdoc::find_last_type_tag(&s.leading).is_some())
}

/// Returns `primary` if it carries a JSDoc `@type` tag, otherwise `fallback`.
/// Ensures an intervening non-`@type` comment (such as `// note`) does not mask
/// an outer `@type` comment (e.g. a line-1 docblock in `Program.comments`), while
/// still stopping at `@type {const}` or empty/malformed `@type` tags.
fn select_comments<'a, M: Dupe, T: Dupe>(
    primary: Option<&'a Syntax<M, T>>,
    fallback: Option<&'a Syntax<M, T>>,
) -> Option<&'a Syntax<M, T>> {
    if has_type_tag(primary) {
        primary
    } else {
        fallback
    }
}

fn parse_found_type_tag<M: JsdocLoc>(loc: &M, doc: jsdoc::Jsdoc) -> Option<Annotation<M, M>> {
    let concrete_loc = loc.as_concrete_loc()?;
    match doc.parse_type(concrete_loc)? {
        ParsedType::Type(annot) => Some(M::from_annot(annot)),
        ParsedType::Const => None,
    }
}

fn type_of_leading<M: JsdocLoc>(
    leading: Option<&[flow_parser::ast::Comment<M>]>,
) -> Option<Annotation<M, M>> {
    let (loc, doc) = jsdoc::find_last_type_tag(leading?)?;
    parse_found_type_tag(loc, doc)
}

fn type_of_comments<M: JsdocLoc, T: Dupe>(
    comments: Option<&Syntax<M, T>>,
) -> Option<Annotation<M, M>> {
    type_of_leading(comments.map(|s| s.leading.as_ref()))
}

fn type_of_leading_chain<M: JsdocLoc>(
    chain: &[Option<&[flow_parser::ast::Comment<M>]>],
) -> Option<Annotation<M, M>> {
    let (loc, doc) = chain
        .iter()
        .copied()
        .flatten()
        .find_map(jsdoc::find_last_type_tag)?;
    parse_found_type_tag(loc, doc)
}

fn type_of_comment_chain<M: JsdocLoc, T: Dupe>(
    chain: &[Option<&Syntax<M, T>>],
) -> Option<Annotation<M, M>> {
    let (loc, doc) = chain
        .iter()
        .copied()
        .flatten()
        .find_map(|s| jsdoc::find_last_type_tag(&s.leading))?;
    parse_found_type_tag(loc, doc)
}

fn pattern_has_annotation<M: Dupe, T: Dupe>(pat: &pattern::Pattern<M, T>) -> bool {
    match pat {
        pattern::Pattern::Identifier { inner, .. } => {
            matches!(inner.annot, AnnotationOrHint::Available(_))
        }
        pattern::Pattern::Object { inner, .. } => {
            matches!(inner.annot, AnnotationOrHint::Available(_))
        }
        pattern::Pattern::Array { inner, .. } => {
            matches!(inner.annot, AnnotationOrHint::Available(_))
        }
        pattern::Pattern::Expression { .. } => false,
    }
}

fn pattern_leading_comments<M: Dupe, T: Dupe>(
    pat: &pattern::Pattern<M, T>,
) -> Option<&[flow_parser::ast::Comment<M>]> {
    match pat {
        pattern::Pattern::Identifier { inner, .. } => {
            inner.name.comments.as_ref().map(|s| s.leading.as_ref())
        }
        pattern::Pattern::Object { inner, .. } => {
            inner.comments.as_ref().map(|s| s.leading.as_ref())
        }
        pattern::Pattern::Array { inner, .. } => {
            inner.comments.as_ref().map(|s| s.leading.as_ref())
        }
        pattern::Pattern::Expression { .. } => None,
    }
}

fn type_of_pattern_comments<M: JsdocLoc, T: Dupe>(
    pat: &pattern::Pattern<M, T>,
) -> Option<Annotation<M, M>> {
    type_of_leading(pattern_leading_comments(pat))
}

fn comments_of_object_key<M: Dupe, T: Dupe>(
    key: &expression::object::Key<M, T>,
) -> Option<&Syntax<M, ()>> {
    match key {
        expression::object::Key::Identifier(id) => id.comments.as_ref(),
        expression::object::Key::StringLiteral((_, lit)) => lit.comments.as_ref(),
        expression::object::Key::NumberLiteral((_, lit)) => lit.comments.as_ref(),
        expression::object::Key::BigIntLiteral((_, lit)) => lit.comments.as_ref(),
        expression::object::Key::Computed(computed) => computed.comments.as_ref(),
        expression::object::Key::PrivateName(priv_name) => priv_name.comments.as_ref(),
    }
}

fn func_has_any_annotation<M: Dupe, T: Dupe>(func: &function::Function<M, T>) -> bool {
    if func.tparams.is_some()
        || !matches!(func.return_, function::ReturnAnnot::Missing(_))
        || func.params.this_.is_some()
        || func.predicate.is_some()
    {
        return true;
    }
    if func.params.params.iter().any(|p| match p {
        function::Param::RegularParam { argument, .. } => pattern_has_annotation(argument),
        function::Param::ParamProperty { .. } => true,
    }) {
        return true;
    }
    if let Some(rest) = &func.params.rest
        && pattern_has_annotation(&rest.argument)
    {
        return true;
    }
    false
}

fn expr_has_explicit_flow_type<M: Dupe, T: Dupe>(expr: &Expression<M, T>) -> bool {
    matches!(
        expr.deref(),
        ExpressionInner::TypeCast { .. }
            | ExpressionInner::AsExpression { .. }
            | ExpressionInner::AsConstExpression { .. }
            | ExpressionInner::TSSatisfies { .. }
    )
}

fn leftmost_comments_of_assignment_left<'a, M: Dupe>(
    pat: &'a pattern::Pattern<M, M>,
) -> Option<&'a Syntax<M, ()>> {
    fn of_expr<'a, M: Dupe>(expr: &'a Expression<M, M>) -> Option<&'a Syntax<M, ()>> {
        match expr.deref() {
            ExpressionInner::Unary { inner, .. }
                if matches!(inner.operator, expression::UnaryOperator::Nonnull) =>
            {
                select_comments(inner.comments.as_ref(), of_expr(&inner.argument))
            }
            ExpressionInner::Member { inner, .. } => {
                select_comments(inner.comments.as_ref(), of_expr(&inner.object))
            }
            ExpressionInner::Identifier { inner, .. } => inner.comments.as_ref(),
            ExpressionInner::This { inner, .. } => inner.comments.as_ref(),
            _ => None,
        }
    }

    match pat {
        pattern::Pattern::Identifier { inner, .. } => inner.name.comments.as_ref(),
        pattern::Pattern::Expression { inner, .. } => of_expr(inner),
        pattern::Pattern::Object { .. } | pattern::Pattern::Array { .. } => None,
    }
}

fn var_declarator<M: JsdocLoc>(
    decl: &statement::VariableDeclaration<M, M>,
    export_comments: Option<&Syntax<M, ()>>,
    idx: usize,
) -> Option<Annotation<M, M>> {
    let declarator = decl.declarations.get(idx)?;
    if pattern_has_annotation(&declarator.id) {
        return None;
    }
    let pat_leading = pattern_leading_comments(&declarator.id);
    if decl.declarations.len() == 1 {
        type_of_leading_chain(&[
            pat_leading,
            decl.comments.as_ref().map(|s| s.leading.as_ref()),
            export_comments.map(|s| s.leading.as_ref()),
        ])
    } else {
        type_of_leading(pat_leading)
    }
}

fn function_decl<M: JsdocLoc>(
    func: &function::Function<M, M>,
    export_comments: Option<&Syntax<M, ()>>,
) -> Option<Annotation<M, M>> {
    if func_has_any_annotation(func) {
        return None;
    }
    type_of_comment_chain(&[func.comments.as_ref(), export_comments])
}

fn pattern<M: JsdocLoc>(pat: &pattern::Pattern<M, M>) -> Option<Annotation<M, M>> {
    if pattern_has_annotation(pat) {
        return None;
    }
    type_of_pattern_comments(pat)
}

fn param<M: JsdocLoc>(param: &function::Param<M, M>) -> Option<Annotation<M, M>> {
    let function::Param::RegularParam { argument, .. } = param else {
        return None;
    };
    pattern(argument)
}

fn rest_param<M: JsdocLoc>(
    argument: &pattern::Pattern<M, M>,
    rest_comments: Option<&Syntax<M, ()>>,
) -> Option<Annotation<M, M>> {
    if pattern_has_annotation(argument) {
        return None;
    }
    type_of_leading_chain(&[
        pattern_leading_comments(argument),
        rest_comments.map(|s| s.leading.as_ref()),
    ])
}

fn class_property<M: JsdocLoc>(prop: &class::Property<M, M>) -> Option<Annotation<M, M>> {
    if !matches!(prop.annot, AnnotationOrHint::Missing(_)) {
        return None;
    }
    type_of_comment_chain(&[
        comments_of_object_key(&prop.key),
        prop.variance.as_ref().and_then(|v| v.comments.as_ref()),
        prop.comments.as_ref(),
        prop.decorators.first().and_then(|d| d.comments.as_ref()),
    ])
}

fn class_private_field<M: JsdocLoc>(prop: &class::PrivateField<M, M>) -> Option<Annotation<M, M>> {
    if !matches!(prop.annot, AnnotationOrHint::Missing(_)) {
        return None;
    }
    type_of_comment_chain(&[
        prop.key.comments.as_ref(),
        prop.variance.as_ref().and_then(|v| v.comments.as_ref()),
        prop.comments.as_ref(),
        prop.decorators.first().and_then(|d| d.comments.as_ref()),
    ])
}

fn class_method<M: JsdocLoc>(method: &class::Method<M, M>) -> Option<Annotation<M, M>> {
    if method.kind == class::MethodKind::Constructor {
        return None;
    }
    let (_, func) = &method.value;
    if func_has_any_annotation(func) {
        return None;
    }
    let annot = type_of_comment_chain(&[
        comments_of_object_key(&method.key),
        method.comments.as_ref(),
        method.decorators.first().and_then(|d| d.comments.as_ref()),
    ])?;
    match method.kind {
        class::MethodKind::Method => {
            matches!(annot.annotation.deref(), TypeInner::Function { .. }).then_some(annot)
        }
        class::MethodKind::Get | class::MethodKind::Set => Some(annot),
        class::MethodKind::Constructor => None,
    }
}

fn object_property<M: JsdocLoc>(
    prop: &expression::object::NormalProperty<M, M>,
) -> Option<Annotation<M, M>> {
    match prop {
        expression::object::NormalProperty::Init { key, value, .. } => {
            if expr_has_explicit_flow_type(value) {
                return None;
            }
            type_of_comments(comments_of_object_key(key))
        }
        expression::object::NormalProperty::Method {
            key,
            value: (_, func),
            ..
        } => {
            if func_has_any_annotation(func) {
                return None;
            }
            type_of_comment_chain(&[comments_of_object_key(key), func.comments.as_ref()])
        }
        expression::object::NormalProperty::Get {
            key,
            value: (_, func),
            comments,
            ..
        }
        | expression::object::NormalProperty::Set {
            key,
            value: (_, func),
            comments,
            ..
        } => {
            if func_has_any_annotation(func) {
                return None;
            }
            type_of_comment_chain(&[comments_of_object_key(key), comments.as_ref()])
        }
    }
}

fn is_member_pattern<M: Dupe, T: Dupe>(pat: &pattern::Pattern<M, T>) -> bool {
    let pattern::Pattern::Expression { inner, .. } = pat else {
        return false;
    };
    let mut cur = inner.deref();
    while let expression::ExpressionInner::Unary { inner: u, .. } = cur.deref()
        && matches!(u.operator, expression::UnaryOperator::Nonnull)
    {
        cur = &u.argument;
    }
    matches!(cur.deref(), expression::ExpressionInner::Member { .. })
}

fn assignment<M: JsdocLoc>(
    expr: &expression::Assignment<M, M>,
    stmt_comments: Option<&Syntax<M, ()>>,
) -> Option<Annotation<M, M>> {
    if expr.operator.is_some()
        || !is_member_pattern(&expr.left)
        || expr_has_explicit_flow_type(&expr.right)
    {
        return None;
    }
    type_of_comment_chain(&[
        expr.comments.as_ref(),
        leftmost_comments_of_assignment_left(&expr.left),
        stmt_comments,
    ])
}

fn export_default_expr<M: JsdocLoc>(
    decl: &statement::ExportDefaultDeclaration<M, M>,
    outer_comments: Option<&Syntax<M, ()>>,
) -> Option<Annotation<M, M>> {
    let statement::export_default_declaration::Declaration::Expression(expr) = &decl.declaration
    else {
        return None;
    };
    if expr_has_explicit_flow_type(expr) {
        return None;
    }
    type_of_comment_chain(&[decl.comments.as_ref(), outer_comments])
}

/// Classifies a JSDoc `@type` annotation applied to a function, method, getter, or setter.
/// `Function` carries both the enclosing `Annotation` and its already-matched `types::Function`.
pub enum FuncAnnot<'a, M: Dupe> {
    Function(&'a Annotation<M, M>, &'a types::Function<M, M>),
    Getter(&'a Annotation<M, M>),
    Setter(&'a Annotation<M, M>),
}

impl<M: Dupe> Clone for FuncAnnot<'_, M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M: Dupe> Copy for FuncAnnot<'_, M> {}

impl<'a, M: JsdocLoc> FuncAnnot<'a, M> {
    pub fn from_annot(annot: &'a Annotation<M, M>) -> Option<Self> {
        match annot.annotation.deref() {
            TypeInner::Function { inner, .. } => Some(Self::Function(annot, inner.as_ref())),
            _ => None,
        }
    }

    pub fn from_class_method(kind: class::MethodKind, annot: &'a Annotation<M, M>) -> Option<Self> {
        match kind {
            class::MethodKind::Method => Self::from_annot(annot),
            class::MethodKind::Get => Some(Self::Getter(annot)),
            class::MethodKind::Set => Some(Self::Setter(annot)),
            class::MethodKind::Constructor => None,
        }
    }

    pub fn as_function(&self) -> Option<&'a types::Function<M, M>> {
        match self {
            Self::Function(_, ft) => Some(ft),
            Self::Getter(_) | Self::Setter(_) => None,
        }
    }

    pub fn function_annot(&self) -> Option<&'a Annotation<M, M>> {
        match self {
            Self::Function(a, _) => Some(a),
            Self::Getter(_) | Self::Setter(_) => None,
        }
    }

    pub fn getter_annot(&self) -> Option<&'a Annotation<M, M>> {
        match self {
            Self::Getter(a) => Some(a),
            Self::Function(_, _) | Self::Setter(_) => None,
        }
    }

    pub fn param_at(&self, index: usize) -> (Option<Annotation<M, M>>, bool) {
        match self {
            Self::Setter(a) if index == 0 => (Some((*a).clone()), false),
            Self::Function(_, ft) => func_param_at(ft, index),
            _ => (None, false),
        }
    }

    pub fn rest_tail(&self, source_param_count: usize) -> Option<Annotation<M, M>> {
        match self {
            Self::Function(_, ft) => rest_tail_annotation(ft, source_param_count),
            Self::Getter(_) | Self::Setter(_) => None,
        }
    }
}

/// Extracts `(name, annot, optional)` from a function type parameter without panicking
/// on an unannotated destructuring parameter.
pub fn func_type_param_parts<M: Dupe>(
    param: &types::function::ParamKind<M, M>,
) -> (
    Option<&flow_parser::ast::Identifier<M, M>>,
    Option<&Type<M, M>>,
    bool,
) {
    match param {
        types::function::ParamKind::Anonymous(t) => (None, Some(t), false),
        types::function::ParamKind::Labeled {
            name,
            annot,
            optional,
        } => (Some(name), Some(annot), *optional),
        types::function::ParamKind::Destructuring(pat) => match pat {
            pattern::Pattern::Identifier { inner, .. } => (
                Some(&inner.name),
                match &inner.annot {
                    AnnotationOrHint::Available(a) => Some(&a.annotation),
                    AnnotationOrHint::Missing(_) => None,
                },
                inner.optional,
            ),
            pattern::Pattern::Object { inner, .. } => (
                None,
                match &inner.annot {
                    AnnotationOrHint::Available(a) => Some(&a.annotation),
                    AnnotationOrHint::Missing(_) => None,
                },
                inner.optional,
            ),
            pattern::Pattern::Array { inner, .. } => (
                None,
                match &inner.annot {
                    AnnotationOrHint::Available(a) => Some(&a.annotation),
                    AnnotationOrHint::Missing(_) => None,
                },
                inner.optional,
            ),
            pattern::Pattern::Expression { .. } => (None, None, false),
        },
    }
}

/// Looks up the JSDoc fallback annotation and optionality for the `index`-th positional JS
/// parameter against a JSDoc function type `ft`.
fn func_param_at<M: JsdocLoc>(
    ft: &types::Function<M, M>,
    index: usize,
) -> (Option<Annotation<M, M>>, bool) {
    use types::tuple;

    if let Some(tp) = ft.params.params.get(index) {
        let (_, t_opt, optional) = func_type_param_parts(&tp.param);
        return (
            t_opt.map(|t| Annotation {
                loc: t.loc().dupe(),
                annotation: t.dupe(),
            }),
            optional,
        );
    }

    let Some(tr) = &ft.params.rest else {
        return (None, false);
    };
    let (_, Some(rest_ty), _) = func_type_param_parts(&tr.argument.param) else {
        return (None, false);
    };
    if let Some(elem) = array_elem_type(rest_ty) {
        return (
            Some(Annotation {
                loc: elem.loc().dupe(),
                annotation: elem,
            }),
            true,
        );
    }
    if let Some((_, _, tup, _)) = tuple_of_type(rest_ty) {
        let mut offset = index - ft.params.params.len();
        for elem in tup.elements.iter() {
            match elem {
                tuple::Element::UnlabeledElement {
                    annot, optional, ..
                } => {
                    if offset == 0 {
                        return (
                            Some(Annotation {
                                loc: annot.loc().dupe(),
                                annotation: annot.clone(),
                            }),
                            *optional,
                        );
                    }
                    offset -= 1;
                }
                tuple::Element::LabeledElement { element, .. } => {
                    if offset == 0 {
                        return (
                            Some(Annotation {
                                loc: element.annot.loc().dupe(),
                                annotation: element.annot.clone(),
                            }),
                            element.optional,
                        );
                    }
                    offset -= 1;
                }
                tuple::Element::SpreadElement { element, .. } => {
                    return array_elem_type(&element.annot)
                        .map(|t| {
                            (
                                Some(Annotation {
                                    loc: t.loc().dupe(),
                                    annotation: t,
                                }),
                                true,
                            )
                        })
                        .unwrap_or((None, false));
                }
            }
        }
    }
    (None, false)
}

/// Maps a JSDoc type-guard parameter name (e.g. `val` in `(val: unknown) => val is string`)
/// by position to the corresponding JS parameter identifier name.
pub fn map_type_guard_param<M: Dupe>(
    ft: &types::Function<M, M>,
    params: &function::Params<M, M>,
    guard_name: &flow_data_structure_wrapper::smol_str::FlowSmolStr,
) -> flow_data_structure_wrapper::smol_str::FlowSmolStr {
    if guard_name.as_str() == "this" {
        return guard_name.dupe();
    }
    for (idx, tp) in ft.params.params.iter().enumerate() {
        if let types::function::ParamKind::Labeled { name, .. } = &tp.param
            && &name.name == guard_name
        {
            if let Some(function::Param::RegularParam {
                argument: pattern::Pattern::Identifier { inner, .. },
                ..
            }) = params.params.get(idx)
            {
                return inner.name.name.dupe();
            }
            break;
        }
    }
    guard_name.dupe()
}

/// Builds the rest-parameter annotation for a JS function with `source_param_count` positional
/// parameters and a trailing `...rest` parameter against a JSDoc function type `ft`.
fn rest_tail_annotation<M: JsdocLoc>(
    ft: &types::Function<M, M>,
    source_param_count: usize,
) -> Option<Annotation<M, M>> {
    use types::tuple;

    let remaining_params = ft.params.params.get(source_param_count..).unwrap_or(&[]);
    if remaining_params.is_empty() {
        let Some(tr) = ft.params.rest.as_ref() else {
            let loc = ft.params.loc.dupe();
            return Some(Annotation {
                loc: loc.dupe(),
                annotation: Type::new(TypeInner::Tuple {
                    loc,
                    inner: Arc::new(types::Tuple {
                        elements: Arc::from([]),
                        inexact: false,
                        comments: None,
                    }),
                }),
            });
        };
        let (_, Some(rest_ty), _) = func_type_param_parts(&tr.argument.param) else {
            return None;
        };
        let consumed_from_rest = source_param_count.saturating_sub(ft.params.params.len());
        if consumed_from_rest == 0 || array_elem_type(rest_ty).is_some() {
            return Some(Annotation {
                loc: rest_ty.loc().dupe(),
                annotation: rest_ty.dupe(),
            });
        }
        if let Some((outer_loc, tup_loc, tup, is_readonly)) = tuple_of_type(rest_ty) {
            let mut skip = consumed_from_rest;
            let mut tail: Vec<tuple::Element<M, M>> = Vec::new();
            for elem in tup.elements.iter() {
                if skip > 0 {
                    match elem {
                        tuple::Element::UnlabeledElement { .. }
                        | tuple::Element::LabeledElement { .. } => {
                            skip -= 1;
                            continue;
                        }
                        tuple::Element::SpreadElement { element, .. } => {
                            if array_elem_type(&element.annot).is_some() {
                                skip = 0;
                                tail.push(elem.clone());
                                continue;
                            }
                            return None;
                        }
                    }
                }
                tail.push(elem.clone());
            }
            let tuple_ty = Type::new(TypeInner::Tuple {
                loc: tup_loc.dupe(),
                inner: Arc::new(types::Tuple {
                    elements: Arc::from(tail),
                    inexact: tup.inexact,
                    comments: None,
                }),
            });
            let annotation = if is_readonly {
                Type::new(TypeInner::ReadOnly {
                    loc: outer_loc.dupe(),
                    inner: Arc::new(types::ReadOnly {
                        argument: tuple_ty,
                        comments: None,
                    }),
                })
            } else {
                tuple_ty
            };
            return Some(Annotation {
                loc: outer_loc.dupe(),
                annotation,
            });
        }
        return None;
    }

    let mut elements: Vec<tuple::Element<M, M>> =
        Vec::with_capacity(remaining_params.len() + usize::from(ft.params.rest.is_some()));
    let first_loc = remaining_params[0].loc.dupe();
    for tp in remaining_params {
        let (name_opt, Some(annot), optional) = func_type_param_parts(&tp.param) else {
            return None;
        };
        match name_opt {
            Some(name) => {
                elements.push(tuple::Element::LabeledElement {
                    loc: tp.loc.dupe(),
                    element: tuple::LabeledElement {
                        name: name.dupe(),
                        annot: annot.dupe(),
                        variance: None,
                        optional,
                    },
                });
            }
            None => {
                elements.push(tuple::Element::UnlabeledElement {
                    loc: tp.loc.dupe(),
                    annot: annot.dupe(),
                    optional,
                });
            }
        }
    }
    if let Some(tr) = &ft.params.rest {
        let (name_opt, Some(annot), _) = func_type_param_parts(&tr.argument.param) else {
            return None;
        };
        elements.push(tuple::Element::SpreadElement {
            loc: tr.loc.dupe(),
            element: tuple::SpreadElement {
                name: name_opt.duped(),
                annot: annot.dupe(),
            },
        });
    }
    let tuple_ty = Type::new(TypeInner::Tuple {
        loc: first_loc.dupe(),
        inner: Arc::new(types::Tuple {
            elements: Arc::from(elements),
            inexact: false,
            comments: None,
        }),
    });
    Some(Annotation {
        loc: first_loc,
        annotation: tuple_ty,
    })
}

fn tuple_of_type<M: Dupe>(ty: &Type<M, M>) -> Option<(&M, &M, &types::Tuple<M, M>, bool)> {
    match ty.deref() {
        TypeInner::Tuple { loc, inner } => Some((loc, loc, inner.as_ref(), false)),
        TypeInner::ReadOnly { loc, inner } => match inner.argument.deref() {
            TypeInner::Tuple {
                loc: tup_loc,
                inner: tup,
            } => Some((loc, tup_loc, tup.as_ref(), true)),
            _ => None,
        },
        _ => None,
    }
}

/// Extracts element type `T` from `T[]`, `readonly T[]`, `Array<T>`, or `ReadonlyArray<T>`.
fn array_elem_type<M: Dupe>(ty: &Type<M, M>) -> Option<Type<M, M>> {
    match ty.deref() {
        TypeInner::Array { inner, .. } => Some(inner.argument.clone()),
        TypeInner::ReadOnly { inner, .. } => match inner.argument.deref() {
            TypeInner::Array { inner: arr, .. } => Some(arr.argument.clone()),
            _ => None,
        },
        TypeInner::Generic { inner, .. } => {
            let types::generic::Identifier::Unqualified(id) = &inner.id else {
                return None;
            };
            if matches!(id.name.as_str(), "Array" | "ReadonlyArray")
                && let Some(targs) = &inner.targs
                && let [elem] = targs.arguments.as_ref()
            {
                Some(elem.clone())
            } else {
                None
            }
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum JsdocNodeKind {
    VarDeclarator,
    FunctionDecl,
    Param,
    RestParam,
    ClassMember,
    ObjectProperty,
    Assignment,
    ExportDefaultExpr,
}

fn select_jsdoc_comments<'a, M: Dupe, T: Dupe>(
    primary: Option<&'a Syntax<M, T>>,
    fallback: Option<&'a Syntax<M, T>>,
) -> Option<&'a Syntax<M, T>> {
    if jsdoc::of_comments(primary).is_some() {
        primary
    } else {
        fallback
    }
}

fn implements_of_comment_chain<M: JsdocLoc>(
    chain: &[Option<&Syntax<M, ()>>],
) -> Option<class::Implements<M, M>> {
    let (comment_loc, doc) = chain
        .iter()
        .find_map(|comments| jsdoc::of_comments(*comments))?;
    let concrete_loc = comment_loc.as_concrete_loc()?;
    let impls = doc.parse_implements(concrete_loc)?;
    Some(M::from_implements(impls))
}

fn leftmost_jsdoc_comments_of_assignment_left<'a, M: Dupe>(
    pat: &'a pattern::Pattern<M, M>,
) -> Option<&'a Syntax<M, ()>> {
    fn of_expr<'a, M: Dupe>(expr: &'a Expression<M, M>) -> Option<&'a Syntax<M, ()>> {
        match expr.deref() {
            ExpressionInner::Unary { inner, .. }
                if matches!(inner.operator, expression::UnaryOperator::Nonnull) =>
            {
                select_jsdoc_comments(inner.comments.as_ref(), of_expr(&inner.argument))
            }
            ExpressionInner::Member { inner, .. } => {
                select_jsdoc_comments(inner.comments.as_ref(), of_expr(&inner.object))
            }
            ExpressionInner::Identifier { inner, .. } => inner.comments.as_ref(),
            ExpressionInner::This { inner, .. } => inner.comments.as_ref(),
            _ => None,
        }
    }

    match pat {
        pattern::Pattern::Identifier { inner, .. } => inner.name.comments.as_ref(),
        pattern::Pattern::Expression { inner, .. } => of_expr(inner),
        pattern::Pattern::Object { .. } | pattern::Pattern::Array { .. } => None,
    }
}

fn is_readonly_comment_chain<M: Dupe>(chain: &[Option<&Syntax<M, ()>>]) -> bool {
    let Some((_, doc)) = chain
        .iter()
        .find_map(|comments| jsdoc::of_comments(*comments))
    else {
        return false;
    };
    doc.is_readonly()
}

#[derive(Debug)]
struct JsdocTypeMapInner<M: Dupe + Ord> {
    entries: BTreeMap<(M, JsdocNodeKind), Annotation<M, M>>,
    annotated_pattern_locs: BTreeSet<M>,
    class_implements: BTreeMap<M, class::Implements<M, M>>,
    readonly_class_members: BTreeSet<M>,
    readonly_object_properties: BTreeSet<M>,
}

/// Pre-resolved active JSDoc `@type` and `@implements` fallback annotations for a single file.
/// Empty when JSDoc checking is disabled or the file has no active JSDoc annotations.
#[derive(Debug, Clone, Default, Dupe)]
pub struct JsdocTypeMap<M: Dupe + Ord> {
    inner: Option<Arc<JsdocTypeMapInner<M>>>,
}

impl<M: Dupe + Ord> JsdocTypeMap<M> {
    pub fn empty() -> Self {
        Self { inner: None }
    }

    pub fn is_empty(&self) -> bool {
        self.inner.is_none()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Annotation<M, M>> {
        self.inner.iter().flat_map(|inner| inner.entries.values())
    }

    pub fn annotated_pattern_locs(&self) -> Option<&BTreeSet<M>> {
        self.inner
            .as_ref()
            .map(|inner| &inner.annotated_pattern_locs)
    }

    fn get(&self, kind: JsdocNodeKind, loc: &M) -> Option<&Annotation<M, M>> {
        self.inner.as_ref()?.entries.get(&(loc.dupe(), kind))
    }

    pub fn var_declarator(&self, id_loc: &M) -> Option<&Annotation<M, M>> {
        self.get(JsdocNodeKind::VarDeclarator, id_loc)
    }

    pub fn function_decl(&self, sig_loc: &M) -> Option<&Annotation<M, M>> {
        self.get(JsdocNodeKind::FunctionDecl, sig_loc)
    }

    pub fn param(&self, arg_loc: &M) -> Option<&Annotation<M, M>> {
        self.get(JsdocNodeKind::Param, arg_loc)
    }

    pub fn rest_param(&self, arg_loc: &M) -> Option<&Annotation<M, M>> {
        self.get(JsdocNodeKind::RestParam, arg_loc)
    }

    pub fn class_member(&self, loc: &M) -> Option<&Annotation<M, M>> {
        self.get(JsdocNodeKind::ClassMember, loc)
    }

    pub fn object_property(&self, loc: &M) -> Option<&Annotation<M, M>> {
        self.get(JsdocNodeKind::ObjectProperty, loc)
    }

    pub fn assignment(&self, assign_loc: &M) -> Option<&Annotation<M, M>> {
        self.get(JsdocNodeKind::Assignment, assign_loc)
    }

    pub fn export_default_expr(&self, default_loc: &M) -> Option<&Annotation<M, M>> {
        self.get(JsdocNodeKind::ExportDefaultExpr, default_loc)
    }

    pub fn class_implements(&self, class_loc: &M) -> Option<&class::Implements<M, M>> {
        self.inner.as_ref()?.class_implements.get(class_loc)
    }

    pub fn is_readonly_class_member(&self, loc: &M) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|inner| inner.readonly_class_members.contains(loc))
    }

    pub fn is_readonly_object_property(&self, loc: &M) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|inner| inner.readonly_object_properties.contains(loc))
    }
}

impl<M: JsdocLoc + Ord> JsdocTypeMap<M> {
    pub fn from_program(program: &Program<M, M>) -> Self {
        if !program
            .all_comments
            .iter()
            .any(|c| c.kind == CommentKind::Block)
        {
            return Self::empty();
        }
        let mut visitor = ActiveJsdocTypeCollector {
            export_comments: None,
            class_outer_comments: None,
            stmt_comments: None,
            entries: BTreeMap::new(),
            annotated_pattern_locs: BTreeSet::new(),
            class_implements: BTreeMap::new(),
            readonly_class_members: BTreeSet::new(),
            readonly_object_properties: BTreeSet::new(),
        };
        let Ok(()) = visitor.program(program);
        if visitor.entries.is_empty()
            && visitor.class_implements.is_empty()
            && visitor.readonly_class_members.is_empty()
            && visitor.readonly_object_properties.is_empty()
        {
            Self::empty()
        } else {
            Self {
                inner: Some(Arc::new(JsdocTypeMapInner {
                    entries: visitor.entries,
                    annotated_pattern_locs: visitor.annotated_pattern_locs,
                    class_implements: visitor.class_implements,
                    readonly_class_members: visitor.readonly_class_members,
                    readonly_object_properties: visitor.readonly_object_properties,
                })),
            }
        }
    }
}

fn record_func_param_locs<M: JsdocLoc + Ord>(
    locs: &mut BTreeSet<M>,
    func: &function::Function<M, M>,
    func_annot: FuncAnnot<'_, M>,
) {
    for (i, param) in func.params.params.iter().enumerate() {
        if func_annot.param_at(i).0.is_some()
            && let function::Param::RegularParam { argument, .. } = param
        {
            locs.insert(argument.loc().dupe());
        }
    }
    if let Some(rest) = &func.params.rest
        && func_annot.rest_tail(func.params.params.len()).is_some()
    {
        locs.insert(rest.argument.loc().dupe());
    }
}

struct ActiveJsdocTypeCollector<'a, M: JsdocLoc + Ord> {
    export_comments: Option<&'a Syntax<M, ()>>,
    class_outer_comments: Option<&'a Syntax<M, ()>>,
    stmt_comments: Option<&'a Syntax<M, ()>>,
    entries: BTreeMap<(M, JsdocNodeKind), Annotation<M, M>>,
    annotated_pattern_locs: BTreeSet<M>,
    class_implements: BTreeMap<M, class::Implements<M, M>>,
    readonly_class_members: BTreeSet<M>,
    readonly_object_properties: BTreeSet<M>,
}

impl<'ast, M: JsdocLoc + Ord> AstVisitor<'ast, M> for ActiveJsdocTypeCollector<'ast, M> {
    fn normalize_loc(loc: &'ast M) -> &'ast M {
        loc
    }

    fn normalize_type(type_: &'ast M) -> &'ast M {
        type_
    }

    fn program(&mut self, program: &'ast Program<M, M>) -> Result<(), !> {
        // The docblock types the first statement after it, not the aliases of its `@typedef` tags.
        let first = program.statements.iter().position(|stmt| {
            !program.comments.as_ref().is_some_and(|comments| {
                comments
                    .leading
                    .iter()
                    .any(|c| loc_contains(&c.loc, stmt.loc()))
            })
        });
        for (i, stmt) in program.statements.iter().enumerate() {
            if Some(i) == first {
                self.export_comments = program.comments.as_ref();
                self.class_outer_comments = program.comments.as_ref();
            }
            let Ok(()) = self.statement(stmt);
            self.export_comments = None;
            self.class_outer_comments = None;
            self.stmt_comments = None;
        }
        Ok(())
    }

    fn statement(&mut self, stmt: &'ast statement::Statement<M, M>) -> Result<(), !> {
        use statement::StatementInner as S;
        if !matches!(
            stmt.deref(),
            S::VariableDeclaration { .. }
                | S::FunctionDeclaration { .. }
                | S::ExportNamedDeclaration { .. }
                | S::ExportDefaultDeclaration { .. }
                | S::Expression { .. }
        ) {
            self.export_comments = None;
        }
        if !matches!(
            stmt.deref(),
            S::ClassDeclaration { .. }
                | S::VariableDeclaration { .. }
                | S::ExportNamedDeclaration { .. }
                | S::ExportDefaultDeclaration { .. }
                | S::Expression { .. }
        ) {
            self.class_outer_comments = None;
        }
        ast_visitor::statement_default(self, stmt)
    }

    fn export_named_declaration(
        &mut self,
        loc: &'ast M,
        decl: &'ast statement::ExportNamedDeclaration<M, M>,
    ) -> Result<(), !> {
        let inherited = self.export_comments.take();
        let class_inherited = self.class_outer_comments.take();
        let outer = select_comments(decl.comments.as_ref(), inherited);
        let class_outer = select_jsdoc_comments(decl.comments.as_ref(), class_inherited);
        if let Some(inner_decl) = &decl.declaration {
            if matches!(
                inner_decl.deref(),
                statement::StatementInner::VariableDeclaration { .. }
                    | statement::StatementInner::FunctionDeclaration { .. }
            ) {
                self.export_comments = outer;
            }
            if matches!(
                inner_decl.deref(),
                statement::StatementInner::ClassDeclaration { .. }
                    | statement::StatementInner::VariableDeclaration { .. }
            ) {
                self.class_outer_comments = class_outer;
            }
        }
        let Ok(()) = ast_visitor::export_named_declaration_default(self, loc, decl);
        self.export_comments = None;
        self.class_outer_comments = None;
        Ok(())
    }

    fn export_default_declaration(
        &mut self,
        loc: &'ast M,
        decl: &'ast statement::ExportDefaultDeclaration<M, M>,
    ) -> Result<(), !> {
        use statement::export_default_declaration::Declaration as D;
        let inherited = self.export_comments.take();
        let class_inherited = self.class_outer_comments.take();
        let outer = select_comments(decl.comments.as_ref(), inherited);
        let class_outer = select_jsdoc_comments(decl.comments.as_ref(), class_inherited);
        match &decl.declaration {
            D::Expression(expr) => {
                if let Some(annot) = export_default_expr(decl, outer) {
                    self.entries.insert(
                        (decl.default.dupe(), JsdocNodeKind::ExportDefaultExpr),
                        annot,
                    );
                }
                if let ExpressionInner::Class {
                    loc: class_loc,
                    inner,
                } = expr.deref()
                    && inner.implements.is_none()
                    && let Some(impls) = implements_of_comment_chain(&[class_outer])
                {
                    self.class_implements.insert(class_loc.dupe(), impls);
                }
            }
            D::Declaration(inner_decl) => match inner_decl.deref() {
                statement::StatementInner::FunctionDeclaration { .. } => {
                    self.export_comments = outer;
                }
                statement::StatementInner::ClassDeclaration { .. } => {
                    self.class_outer_comments = class_outer;
                }
                _ => {}
            },
        }
        let Ok(()) = ast_visitor::export_default_declaration_default(self, loc, decl);
        self.export_comments = None;
        self.class_outer_comments = None;
        Ok(())
    }

    fn class_declaration(&mut self, loc: &'ast M, cls: &'ast class::Class<M, M>) -> Result<(), !> {
        let outer = self.class_outer_comments.take();
        if cls.implements.is_none()
            && let Some(impls) = implements_of_comment_chain(&[
                cls.comments.as_ref(),
                cls.class_decorators
                    .first()
                    .and_then(|d| d.comments.as_ref()),
                outer,
            ])
        {
            self.class_implements.insert(loc.dupe(), impls);
        }
        let Ok(()) = ast_visitor::class_declaration_default(self, loc, cls);
        Ok(())
    }

    fn expression_statement(
        &mut self,
        loc: &'ast M,
        stmt: &'ast statement::Expression<M, M>,
    ) -> Result<(), !> {
        let inherited = self.export_comments.take();
        let class_inherited = self.class_outer_comments.take();
        if let expression::ExpressionInner::Assignment { inner, .. } = stmt.expression.deref() {
            if is_member_pattern(&inner.left) {
                self.stmt_comments = select_comments(stmt.comments.as_ref(), inherited);
            }
            if inner.operator.is_none()
                && (is_member_pattern(&inner.left)
                    || matches!(inner.left, pattern::Pattern::Identifier { .. }))
                && let ExpressionInner::Class {
                    loc: class_loc,
                    inner: cls,
                } = inner.right.deref()
                && cls.implements.is_none()
            {
                let stmt_outer = select_jsdoc_comments(stmt.comments.as_ref(), class_inherited);
                let left_outer = select_jsdoc_comments(
                    leftmost_jsdoc_comments_of_assignment_left(&inner.left),
                    stmt_outer,
                );
                let assign_outer = select_jsdoc_comments(inner.comments.as_ref(), left_outer);
                if let Some(impls) = implements_of_comment_chain(&[assign_outer]) {
                    self.class_implements.insert(class_loc.dupe(), impls);
                }
            }
        }
        let Ok(()) = ast_visitor::expression_statement_default(self, loc, stmt);
        self.stmt_comments = None;
        Ok(())
    }

    fn variable_declaration(
        &mut self,
        loc: &'ast M,
        decl: &'ast statement::VariableDeclaration<M, M>,
    ) -> Result<(), !> {
        let export_comments = self.export_comments.take();
        let class_outer = self.class_outer_comments.take();
        for (idx, declarator) in decl.declarations.iter().enumerate() {
            if let Some(annot) = var_declarator(decl, export_comments, idx) {
                let id_loc = declarator.id.loc().dupe();
                self.annotated_pattern_locs.insert(id_loc.dupe());
                self.entries
                    .insert((id_loc, JsdocNodeKind::VarDeclarator), annot);
            }
        }
        if let [declarator] = decl.declarations.as_ref()
            && let Some(init) = &declarator.init
            && let ExpressionInner::Class {
                loc: class_loc,
                inner: cls,
            } = init.deref()
            && cls.implements.is_none()
        {
            let var_outer = select_jsdoc_comments(decl.comments.as_ref(), class_outer);
            if let Some(impls) = implements_of_comment_chain(&[var_outer]) {
                self.class_implements.insert(class_loc.dupe(), impls);
            }
        }
        let Ok(()) = ast_visitor::variable_declaration_default(self, loc, decl);
        Ok(())
    }

    fn function_declaration(
        &mut self,
        loc: &'ast M,
        func: &'ast function::Function<M, M>,
    ) -> Result<(), !> {
        let export_comments = self.export_comments.take();
        if let Some(annot) = function_decl(func, export_comments) {
            if let Some(jf) = FuncAnnot::from_annot(&annot) {
                record_func_param_locs(&mut self.annotated_pattern_locs, func, jf);
            }
            self.entries
                .insert((func.sig_loc.dupe(), JsdocNodeKind::FunctionDecl), annot);
        }
        let Ok(()) = ast_visitor::function_declaration_default(self, loc, func);
        Ok(())
    }

    fn function_param(&mut self, p: &'ast function::Param<M, M>) -> Result<(), !> {
        if let Some(annot) = param(p)
            && let function::Param::RegularParam { argument, .. } = p
        {
            let arg_loc = argument.loc().dupe();
            self.annotated_pattern_locs.insert(arg_loc.dupe());
            self.entries.insert((arg_loc, JsdocNodeKind::Param), annot);
        }
        let Ok(()) = ast_visitor::function_param_default(self, p);
        Ok(())
    }

    fn function_rest_param(&mut self, rest: &'ast function::RestParam<M, M>) -> Result<(), !> {
        if let Some(annot) = rest_param(&rest.argument, rest.comments.as_ref()) {
            let arg_loc = rest.argument.loc().dupe();
            self.annotated_pattern_locs.insert(arg_loc.dupe());
            self.entries
                .insert((arg_loc, JsdocNodeKind::RestParam), annot);
        }
        let Ok(()) = ast_visitor::function_rest_param_default(self, rest);
        Ok(())
    }

    fn class_property(&mut self, prop: &'ast class::Property<M, M>) -> Result<(), !> {
        if prop.variance.is_none()
            && is_readonly_comment_chain(&[
                comments_of_object_key(&prop.key),
                prop.comments.as_ref(),
                prop.decorators.first().and_then(|d| d.comments.as_ref()),
            ])
        {
            self.readonly_class_members.insert(prop.loc.dupe());
        }
        if let Some(annot) = class_property(prop) {
            self.entries
                .insert((prop.loc.dupe(), JsdocNodeKind::ClassMember), annot);
        }
        let Ok(()) = ast_visitor::class_property_default(self, prop);
        Ok(())
    }

    fn class_private_field(&mut self, prop: &'ast class::PrivateField<M, M>) -> Result<(), !> {
        if prop.variance.is_none()
            && is_readonly_comment_chain(&[
                prop.key.comments.as_ref(),
                prop.comments.as_ref(),
                prop.decorators.first().and_then(|d| d.comments.as_ref()),
            ])
        {
            self.readonly_class_members.insert(prop.loc.dupe());
        }
        if let Some(annot) = class_private_field(prop) {
            self.entries
                .insert((prop.loc.dupe(), JsdocNodeKind::ClassMember), annot);
        }
        let Ok(()) = ast_visitor::class_private_field_default(self, prop);
        Ok(())
    }

    fn class_method(&mut self, method: &'ast class::Method<M, M>) -> Result<(), !> {
        if let Some(annot) = class_method(method) {
            if let Some(jf) = FuncAnnot::from_class_method(method.kind, &annot) {
                record_func_param_locs(&mut self.annotated_pattern_locs, &method.value.1, jf);
            }
            self.entries
                .insert((method.loc.dupe(), JsdocNodeKind::ClassMember), annot);
        }
        let Ok(()) = ast_visitor::class_method_default(self, method);
        Ok(())
    }

    fn object_property(
        &mut self,
        prop: &'ast expression::object::NormalProperty<M, M>,
    ) -> Result<(), !> {
        if let expression::object::NormalProperty::Init { key, value, .. } = prop {
            if is_readonly_comment_chain(&[comments_of_object_key(key)]) {
                self.readonly_object_properties.insert(prop.loc().dupe());
            }
            if let ExpressionInner::Class {
                loc: class_loc,
                inner: cls,
            } = value.deref()
                && cls.implements.is_none()
                && let Some(impls) = implements_of_comment_chain(&[comments_of_object_key(key)])
            {
                self.class_implements.insert(class_loc.dupe(), impls);
            }
        }
        if let Some(annot) = object_property(prop) {
            match prop {
                expression::object::NormalProperty::Method {
                    value: (_, func), ..
                } => {
                    if let Some(jf) = FuncAnnot::from_annot(&annot) {
                        record_func_param_locs(&mut self.annotated_pattern_locs, func, jf);
                    }
                }
                expression::object::NormalProperty::Set {
                    value: (_, func), ..
                } => {
                    record_func_param_locs(
                        &mut self.annotated_pattern_locs,
                        func,
                        FuncAnnot::Setter(&annot),
                    );
                }
                expression::object::NormalProperty::Init { .. }
                | expression::object::NormalProperty::Get { .. } => {}
            }
            self.entries
                .insert((prop.loc().dupe(), JsdocNodeKind::ObjectProperty), annot);
        }
        let Ok(()) = ast_visitor::object_property_default(self, prop);
        Ok(())
    }

    fn assignment(
        &mut self,
        loc: &'ast M,
        expr: &'ast expression::Assignment<M, M>,
    ) -> Result<(), !> {
        let stmt_comments = self.stmt_comments.take();
        if let Some(annot) = assignment(expr, stmt_comments) {
            self.entries
                .insert((loc.dupe(), JsdocNodeKind::Assignment), annot);
        }
        let Ok(()) = ast_visitor::assignment_default(self, loc, expr);
        Ok(())
    }
}

/// Declares the type alias or opaque type of each JSDoc `@typedef` / `@opaque` comment that sits
/// between two statements of the program or of a block: exported at the top level (unless preceded
/// by `@flow-no-export`), local in a block. A top-level declaration spans its whole comment, so
/// that code inserted before or after it lands outside the comment.
pub fn declare_typedefs(
    file: &FileKey,
    check_jsdoc: bool,
    program: Program<Loc, Loc>,
) -> Program<Loc, Loc> {
    if !check_jsdoc || !enabled_for_file(file) {
        return program;
    }
    let typedefs: Vec<(Loc, jsdoc::TypeDecl)> = program
        .all_comments
        .iter()
        .filter(|c| {
            c.kind == CommentKind::Block
                && (c.text.contains("@typedef") || c.text.contains("@opaque"))
        })
        .filter_map(|c| Some((c, jsdoc::parse(&c.text)?)))
        .flat_map(|(c, doc)| {
            doc.parse_type_decls(&c.loc)
                .into_iter()
                .map(|decl| (c.loc.dupe(), decl))
        })
        .collect();
    if typedefs.is_empty() {
        return program;
    }
    TypedefDeclarer { typedefs }.map_program(&program)
}

struct TypedefDeclarer {
    typedefs: Vec<(Loc, jsdoc::TypeDecl)>,
}

impl TypedefDeclarer {
    /// Adds to `mapped`, the mapped `stmts`, the aliases of the typedef comments within `range`
    /// that no statement contains, each before the first statement after its comment.
    fn declare(
        &self,
        range: Option<&Loc>,
        stmts: &[statement::Statement<Loc, Loc>],
        mapped: Arc<[statement::Statement<Loc, Loc>]>,
        export: bool,
    ) -> Arc<[statement::Statement<Loc, Loc>]> {
        let (start, end) = match range {
            None => (0, self.typedefs.len()),
            Some(range) => (
                self.typedefs
                    .partition_point(|(comment_loc, _)| comment_loc.start < range.start),
                self.typedefs
                    .partition_point(|(comment_loc, _)| comment_loc.start < range.end),
            ),
        };
        let mut aliases = self.typedefs[start..end]
            .iter()
            .filter_map(|(comment_loc, typedef)| {
                let index = stmts.partition_point(|stmt| stmt.loc().end <= comment_loc.start);
                let in_gap = stmts
                    .get(index)
                    .is_none_or(|stmt| stmt.loc().start >= comment_loc.end);
                in_gap.then(|| (index, typedef_statement(comment_loc, typedef, export)))
            })
            .peekable();
        if aliases.peek().is_none() {
            return mapped;
        }
        let mut body = Vec::with_capacity(mapped.len() + end - start);
        for (i, stmt) in mapped.iter().enumerate() {
            while let Some((_, alias)) = aliases.next_if(|(index, _)| *index == i) {
                body.push(alias);
            }
            body.push(stmt.dupe());
        }
        body.extend(aliases.map(|(_, alias)| alias));
        body.into()
    }
}

fn typedef_statement(
    comment_loc: &Loc,
    decl: &jsdoc::TypeDecl,
    toplevel: bool,
) -> statement::Statement<Loc, Loc> {
    match decl {
        jsdoc::TypeDecl::Typedef(typedef) => {
            let export = toplevel && !typedef.no_export;
            let stmt_loc = if toplevel && !export {
                comment_loc.dupe()
            } else {
                typedef.loc.dupe()
            };
            let alias = statement::Statement::new(statement::StatementInner::TypeAlias {
                loc: stmt_loc,
                inner: Arc::new(statement::TypeAlias {
                    id: typedef.id.dupe(),
                    tparams: typedef.tparams.clone(),
                    right: typedef.right.dupe(),
                    comments: None,
                }),
            });
            if !export {
                return alias;
            }
            statement::Statement::new(statement::StatementInner::ExportNamedDeclaration {
                loc: comment_loc.dupe(),
                inner: Arc::new(statement::ExportNamedDeclaration {
                    declaration: Some(alias),
                    specifiers: None,
                    source: None,
                    attributes: None,
                    export_kind: statement::ExportKind::ExportType,
                    phase: None,
                    comments: None,
                }),
            })
        }
        jsdoc::TypeDecl::Opaque(opaque) => {
            let export = toplevel && !opaque.no_export;
            let stmt_loc = if toplevel && !export {
                comment_loc.dupe()
            } else {
                opaque.loc.dupe()
            };
            let otype = Arc::new(statement::OpaqueType {
                id: opaque.id.dupe(),
                tparams: opaque.tparams.clone(),
                impl_type: opaque.impl_type.clone(),
                lower_bound: opaque.lower_bound.clone(),
                upper_bound: opaque.upper_bound.clone(),
                legacy_upper_bound: None,
                comments: None,
            });
            if opaque.impl_type.is_some() {
                let stmt = statement::Statement::new(statement::StatementInner::OpaqueType {
                    loc: stmt_loc,
                    inner: otype,
                });
                if !export {
                    return stmt;
                }
                statement::Statement::new(statement::StatementInner::ExportNamedDeclaration {
                    loc: comment_loc.dupe(),
                    inner: Arc::new(statement::ExportNamedDeclaration {
                        declaration: Some(stmt),
                        specifiers: None,
                        source: None,
                        attributes: None,
                        export_kind: statement::ExportKind::ExportType,
                        phase: None,
                        comments: None,
                    }),
                })
            } else {
                if !export {
                    return statement::Statement::new(
                        statement::StatementInner::DeclareOpaqueType {
                            loc: stmt_loc,
                            inner: otype,
                        },
                    );
                }
                statement::Statement::new(statement::StatementInner::DeclareExportDeclaration {
                    loc: comment_loc.dupe(),
                    inner: Arc::new(statement::DeclareExportDeclaration {
                        default: None,
                        declaration: Some(
                            statement::declare_export_declaration::Declaration::NamedOpaqueType {
                                loc: opaque.loc.dupe(),
                                declaration: otype,
                            },
                        ),
                        specifiers: None,
                        source: None,
                        comments: None,
                    }),
                })
            }
        }
    }
}

impl<'ast> AstVisitor<'ast, Loc, Loc, &'ast Loc, !> for TypedefDeclarer {
    fn normalize_loc(loc: &'ast Loc) -> &'ast Loc {
        loc
    }

    fn normalize_type(type_: &'ast Loc) -> &'ast Loc {
        type_
    }

    fn map_program(&mut self, program: &'ast Program<Loc, Loc>) -> Program<Loc, Loc> {
        let mapped = ast_visitor::map_program_default(self, program);
        Program {
            statements: self.declare(None, &program.statements, mapped.statements, true),
            ..mapped
        }
    }

    fn map_block(
        &mut self,
        loc: &'ast Loc,
        block: &'ast statement::Block<Loc, Loc>,
    ) -> statement::Block<Loc, Loc> {
        let mapped = ast_visitor::map_block_default(self, loc, block);
        statement::Block {
            body: self.declare(Some(loc), &block.body, mapped.body, false),
            ..mapped
        }
    }

    fn map_class_static_block(
        &mut self,
        block: &'ast class::StaticBlock<Loc, Loc>,
    ) -> class::StaticBlock<Loc, Loc> {
        let mapped = ast_visitor::map_class_static_block_default(self, block);
        class::StaticBlock {
            body: self.declare(Some(&block.loc), &block.body, mapped.body, false),
            ..mapped
        }
    }
}
