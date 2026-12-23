/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use std::ops::Deref;
use std::sync::Arc;

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;

use crate::ast;
use crate::ast::Identifier;
use crate::ast::IdentifierInner;
use crate::ast::Syntax;
use crate::ast::types;
use crate::ast::types::Annotation;
use crate::ast::types::TypeInner;
use crate::ast_visitor;
use crate::ast_visitor::AstVisitor;
use crate::loc::Loc;
use crate::loc::Position;
use crate::parser_env::ParserEnv;
use crate::parser_env::init_jsdoc_type_env;
use crate::parser_env::try_parse::Rollback;
use crate::type_parser;

pub mod param {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Optionality {
        NotOptional,
        Optional,
        OptionalWithDefault(String),
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Info {
        pub description: Option<String>,
        pub optional: Optionality,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Path {
        Name,
        Element(Box<Path>),
        Member(Box<Path>, String),
    }

    pub type T = Vec<(Path, Info)>;
}

pub struct Params(pub Vec<(String, param::T)>);

pub struct UnrecognizedTags(pub Vec<(String, Option<String>)>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeTag {
    pub raw: String,
    pub line_offset: i32,
    pub column: i32,
}

/// `@typedef {Type} Name`, with the raw name and its position kept like the type's, and the
/// `@template` / `@flow-no-export` tags written before it, after any earlier typedef or opaque
/// declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedefTag {
    pub type_: TypeTag,
    pub name: TypeTag,
    pub templates: Vec<TemplateTag>,
    pub no_export: bool,
}

/// Flow-specific `@opaque Name [super {Lower}] [extends {Upper}] [= {Impl}]`, with the
/// `@template` / `@flow-no-export` tags written before it, after any earlier typedef or opaque
/// declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpaqueTag {
    pub name: TypeTag,
    pub lower_bound: Option<TypeTag>,
    pub upper_bound: Option<TypeTag>,
    pub impl_type: Option<TypeTag>,
    pub templates: Vec<TemplateTag>,
    pub no_export: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeDeclTag {
    Typedef(TypedefTag),
    Opaque(OpaqueTag),
}

/// `@template {Constraint} T, U`. As in TypeScript, the constraint bounds the first parameter
/// only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateTag {
    pub constraint: Option<TypeTag>,
    pub params: Vec<TemplateParam>,
}

/// `const T`, `in T`, `out T`, or bracketed with a default: `[T=Default]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateParam {
    pub modifiers: Vec<TypeTag>,
    pub name: TypeTag,
    pub default: Option<TypeTag>,
}

pub enum ParsedType {
    Type(Annotation<Loc, Loc>),
    Const,
}

/// The type alias declared by a `@typedef` tag. `loc` spans its type parameters, type and name.
pub struct Typedef {
    pub loc: Loc,
    pub id: Identifier<Loc, Loc>,
    pub tparams: Option<types::TypeParams<Loc, Loc>>,
    pub right: types::Type<Loc, Loc>,
    pub no_export: bool,
}

/// The opaque type declared by an `@opaque` tag. `loc` spans its type parameters, name, bounds,
/// and implementation type.
pub struct OpaqueTypedef {
    pub loc: Loc,
    pub id: Identifier<Loc, Loc>,
    pub tparams: Option<types::TypeParams<Loc, Loc>>,
    pub lower_bound: Option<types::Type<Loc, Loc>>,
    pub upper_bound: Option<types::Type<Loc, Loc>>,
    pub impl_type: Option<types::Type<Loc, Loc>>,
    pub no_export: bool,
}

pub enum TypeDecl {
    Typedef(Typedef),
    Opaque(OpaqueTypedef),
}

pub struct Jsdoc {
    description: Option<String>,
    params: Params,
    deprecated: Option<String>,
    type_tag: Option<TypeTag>,
    type_decl_tags: Vec<TypeDeclTag>,
    /// `@template` tags not yet followed by a `@typedef` or `@opaque`.
    template_tags: Vec<TemplateTag>,
    /// Pending `@flow-no-export` tag for the next `@typedef` or `@opaque` in this comment.
    no_export: bool,
    implements_tags: Vec<TypeTag>,
    readonly_tag: Option<TypeTag>,
    /// The line offset and column where the text read by the last `@typedef`, `@opaque`,
    /// `@template`, or `@implements` tag ends. An `@` before it is part of that text, not a tag.
    tag_text_end: (i32, i32),
    unrecognized_tags: UnrecognizedTags,
}

// *************
// * accessors *
// *************

impl Jsdoc {
    pub fn description(&self) -> &Option<String> {
        &self.description
    }

    pub fn params(&self) -> &Params {
        &self.params
    }

    pub fn deprecated(&self) -> Option<&String> {
        self.deprecated.as_ref()
    }

    pub fn type_tag(&self) -> Option<&TypeTag> {
        self.type_tag.as_ref()
    }

    pub fn type_decl_tags(&self) -> &[TypeDeclTag] {
        &self.type_decl_tags
    }

    pub fn implements_tags(&self) -> &[TypeTag] {
        &self.implements_tags
    }

    pub fn is_readonly(&self) -> bool {
        self.readonly_tag.is_some()
    }

    pub fn unrecognized_tags(&self) -> &UnrecognizedTags {
        &self.unrecognized_tags
    }

    pub fn parse_type(&self, comment_loc: &Loc) -> Option<ParsedType> {
        let tag = self.type_tag.as_ref()?;
        let trimmed = tag.raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed == "const" {
            return Some(ParsedType::Const);
        }
        let ty = tag.parse_jsdoc_type(comment_loc)?;
        let loc = ty.loc().dupe();
        Some(ParsedType::Type(Annotation {
            loc,
            annotation: ty,
        }))
    }

    /// The type aliases and opaque types declared by the `@typedef` and `@opaque` tags of this
    /// comment, in source order. An object typedef that lists its properties with `@property` tags
    /// is not supported, and declares nothing.
    pub fn parse_type_decls(&self, comment_loc: &Loc) -> Vec<TypeDecl> {
        let has_property_tags = self
            .unrecognized_tags
            .0
            .iter()
            .any(|(name, _)| matches!(name.as_str(), "property" | "prop"));
        self.type_decl_tags
            .iter()
            .filter_map(|tag| match tag {
                TypeDeclTag::Typedef(tag) => {
                    if has_property_tags && is_object_type_reference(&tag.type_.raw) {
                        return None;
                    }
                    let tparams = type_params(comment_loc, &tag.templates)?;
                    let id = tag
                        .name
                        .parse(comment_loc, type_parser::parse_jsdoc_type_identifier)?;
                    let right = tag.type_.parse_jsdoc_type(comment_loc)?;
                    let first_loc = tparams.as_ref().map_or_else(|| right.loc(), |tps| &tps.loc);
                    Some(TypeDecl::Typedef(Typedef {
                        loc: Loc::between(first_loc, &id.loc),
                        id,
                        tparams,
                        right,
                        no_export: tag.no_export,
                    }))
                }
                TypeDeclTag::Opaque(tag) => {
                    let tparams = type_params(comment_loc, &tag.templates)?;
                    let id = tag
                        .name
                        .parse(comment_loc, type_parser::parse_jsdoc_type_identifier)?;
                    let lower_bound = match &tag.lower_bound {
                        Some(bound) => Some(bound.parse_jsdoc_type(comment_loc)?),
                        None => None,
                    };
                    let upper_bound = match &tag.upper_bound {
                        Some(bound) => Some(bound.parse_jsdoc_type(comment_loc)?),
                        None => None,
                    };
                    let impl_type = match &tag.impl_type {
                        Some(impl_ty) => Some(impl_ty.parse_jsdoc_type(comment_loc)?),
                        None => None,
                    };
                    let first_loc = tparams.as_ref().map_or(&id.loc, |tps| &tps.loc);
                    let last_loc = impl_type
                        .as_ref()
                        .or(upper_bound.as_ref())
                        .or(lower_bound.as_ref())
                        .map_or(&id.loc, |t| t.loc());
                    Some(TypeDecl::Opaque(OpaqueTypedef {
                        loc: Loc::between(first_loc, last_loc),
                        id,
                        tparams,
                        lower_bound,
                        upper_bound,
                        impl_type,
                        no_export: tag.no_export,
                    }))
                }
            })
            .collect()
    }

    /// The `implements` clause declared by the `@implements` tags of this comment.
    pub fn parse_implements(&self, comment_loc: &Loc) -> Option<ast::class::Implements<Loc, Loc>> {
        let interfaces: Vec<ast::class::implements::Interface<Loc, Loc>> = self
            .implements_tags
            .iter()
            .filter_map(|tag| {
                let mut iface =
                    tag.parse(comment_loc, type_parser::parse_jsdoc_implements_interface)?;
                if let Some(ref targs) = iface.targs {
                    let mut normalizer = JsdocTypeNormalizer;
                    iface.targs = Some(normalizer.map_type_args(targs));
                }
                Some(iface)
            })
            .collect();
        let (Some(first), Some(last)) = (interfaces.first(), interfaces.last()) else {
            return None;
        };
        Some(ast::class::Implements {
            loc: Loc::between(&first.loc, &last.loc),
            interfaces: interfaces.into(),
            comments: None,
        })
    }
}

/// The type parameters declared by `@template` tags, or `None` if one does not parse.
fn type_params(
    comment_loc: &Loc,
    templates: &[TemplateTag],
) -> Option<Option<types::TypeParams<Loc, Loc>>> {
    let params = templates
        .iter()
        .flat_map(|template| {
            template.params.iter().enumerate().map(|(i, param)| {
                let constraint = template.constraint.as_ref().filter(|_| i == 0);
                param.parse(comment_loc, constraint)
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let (Some(first), Some(last)) = (params.first(), params.last()) else {
        return Some(None);
    };
    Some(Some(types::TypeParams {
        loc: Loc::between(&first.loc, &last.loc),
        params: params.into(),
        comments: None,
    }))
}

impl TemplateParam {
    fn parse(
        &self,
        comment_loc: &Loc,
        constraint: Option<&TypeTag>,
    ) -> Option<types::TypeParam<Loc, Loc>> {
        let name = self
            .name
            .parse(comment_loc, type_parser::parse_jsdoc_type_identifier)?;
        let bound = match constraint {
            Some(constraint) => Some(constraint.parse_jsdoc_type(comment_loc)?),
            None => None,
        };
        let default = match &self.default {
            Some(default) => Some(default.parse_jsdoc_type(comment_loc)?),
            None => None,
        };
        let modifier_loc = |keyword: &str| {
            self.modifiers
                .iter()
                .find(|modifier| modifier.raw == keyword)
                .map(|modifier| modifier.keyword_loc(comment_loc))
        };
        let variance = match (modifier_loc("in"), modifier_loc("out")) {
            (None, None) => None,
            (Some(loc), None) => Some((loc, ast::VarianceKind::In)),
            (None, Some(loc)) => Some((loc, ast::VarianceKind::Out)),
            (Some(in_loc), Some(out_loc)) => {
                Some((Loc::between(&in_loc, &out_loc), ast::VarianceKind::InOut))
            }
        }
        .map(|(loc, kind)| ast::Variance {
            loc,
            kind,
            comments: None,
        });
        let const_ = modifier_loc("const").map(|loc| types::type_param::ConstModifier {
            loc,
            comments: None,
        });
        let start = match (&bound, self.modifiers.first()) {
            (Some(bound), _) => bound.loc().dupe(),
            (None, Some(modifier)) => modifier.keyword_loc(comment_loc),
            (None, None) => name.loc.dupe(),
        };
        let end = default.as_ref().map_or(&name.loc, |d| d.loc()).dupe();
        Some(types::TypeParam {
            loc: Loc::between(&start, &end),
            bound: match bound {
                Some(bound) => types::AnnotationOrHint::Available(Annotation {
                    loc: bound.loc().dupe(),
                    annotation: bound,
                }),
                None => types::AnnotationOrHint::Missing(name.loc.dupe()),
            },
            bound_kind: types::type_param::BoundKind::Extends,
            name,
            variance,
            default,
            const_,
        })
    }
}

/// `Object`, `object`, or an array of them: the types TypeScript completes from `@property` tags.
fn is_object_type_reference(raw: &str) -> bool {
    let mut element = raw.trim();
    while let Some(stripped) = element.strip_suffix("[]") {
        element = stripped.trim_end();
    }
    matches!(element, "Object" | "object")
}

impl TypeTag {
    /// `comment_loc.start` points to `/*`; `comment.text` starts immediately after `/*`.
    fn start(&self, comment_loc: &Loc) -> Position {
        if self.line_offset == 0 {
            Position {
                line: comment_loc.start.line,
                column: comment_loc.start.column + 2 + self.column,
            }
        } else {
            Position {
                line: comment_loc.start.line + self.line_offset,
                column: self.column,
            }
        }
    }

    fn parse<T>(
        &self,
        comment_loc: &Loc,
        parse: impl FnOnce(&mut ParserEnv) -> Result<T, Rollback>,
    ) -> Option<T> {
        let mut env = init_jsdoc_type_env(
            comment_loc.source.dupe(),
            &self.raw,
            self.start(comment_loc),
        );
        let result = parse(&mut env).ok()?;
        if !env.errors().is_empty() {
            return None;
        }
        Some(result)
    }

    fn parse_jsdoc_type(&self, comment_loc: &Loc) -> Option<types::Type<Loc, Loc>> {
        let ty = self.parse(comment_loc, type_parser::parse_jsdoc_type)?;
        let mut normalizer = JsdocTypeNormalizer;
        Some(normalizer.map_type_(&ty))
    }

    /// The location of a keyword written on a single line.
    fn keyword_loc(&self, comment_loc: &Loc) -> Loc {
        let start = self.start(comment_loc);
        Loc {
            source: comment_loc.source.dupe(),
            start,
            end: Position {
                line: start.line,
                column: start.column + self.raw.len() as i32,
            },
        }
    }
}

struct JsdocTypeNormalizer;

impl<'ast> AstVisitor<'ast, Loc, Loc, &'ast Loc, !> for JsdocTypeNormalizer {
    fn normalize_loc(loc: &'ast Loc) -> &'ast Loc {
        loc
    }

    fn normalize_type(type_: &'ast Loc) -> &'ast Loc {
        type_
    }

    fn map_type_(&mut self, t: &'ast types::Type<Loc, Loc>) -> types::Type<Loc, Loc> {
        let mapped = ast_visitor::map_type_default(self, t);
        match mapped.deref() {
            TypeInner::Exists { loc, comments } => types::Type::new(TypeInner::Any {
                loc: loc.dupe(),
                comments: comments.dupe(),
            }),
            TypeInner::Nullable { loc, inner } => {
                // Keep union member locs in strict source order (`start ASC, end DESC`) so
                // downstream `packed_locs` consumers can push them in AST order without reordering.
                let arg_loc = inner.argument.loc();
                let is_prefix = loc.start < arg_loc.start;
                let q_loc = if is_prefix {
                    Loc {
                        source: loc.source.dupe(),
                        start: loc.start,
                        end: Position {
                            line: loc.start.line,
                            column: loc.start.column + 1,
                        },
                    }
                } else {
                    Loc {
                        source: loc.source.dupe(),
                        start: arg_loc.end,
                        end: loc.end,
                    }
                };
                let null_t = types::Type::new(TypeInner::Null {
                    loc: q_loc,
                    comments: None,
                });
                let (t0, t1) = if is_prefix {
                    (null_t, inner.argument.dupe())
                } else {
                    (inner.argument.dupe(), null_t)
                };
                types::Type::new(TypeInner::Union {
                    loc: loc.dupe(),
                    inner: Arc::new(types::Union {
                        types: (t0, t1, Vec::new()),
                        comments: inner.comments.dupe(),
                    }),
                })
            }
            TypeInner::Generic { loc, inner } => normalize_jsdoc_generic(loc.dupe(), inner),
            _ => mapped,
        }
    }
}

fn normalize_jsdoc_generic(loc: Loc, g: &Arc<types::Generic<Loc, Loc>>) -> types::Type<Loc, Loc> {
    if let types::generic::Identifier::Unqualified(ref id) = g.id {
        if g.targs.is_none() {
            match id.name.as_str() {
                "String" => {
                    return types::Type::new(TypeInner::String {
                        loc,
                        comments: g.comments.dupe(),
                    });
                }
                "Number" => {
                    return types::Type::new(TypeInner::Number {
                        loc,
                        comments: g.comments.dupe(),
                    });
                }
                "Boolean" => {
                    return types::Type::new(TypeInner::Boolean {
                        loc,
                        raw: types::BooleanRaw::Boolean,
                        comments: g.comments.dupe(),
                    });
                }
                "Void" => {
                    return types::Type::new(TypeInner::Void {
                        loc,
                        comments: g.comments.dupe(),
                    });
                }
                "Undefined" => {
                    return types::Type::new(TypeInner::Undefined {
                        loc,
                        comments: g.comments.dupe(),
                    });
                }
                "Null" => {
                    return types::Type::new(TypeInner::Null {
                        loc,
                        comments: g.comments.dupe(),
                    });
                }
                "object" => {
                    return types::Type::new(TypeInner::Interface {
                        loc: loc.dupe(),
                        inner: Arc::new(types::Interface {
                            extends: Arc::from([]),
                            body: (
                                loc,
                                types::Object {
                                    exact: false,
                                    inexact: false,
                                    properties: Arc::from([]),
                                    separator: None,
                                    comments: None,
                                },
                            ),
                            comments: g.comments.dupe(),
                        }),
                    });
                }
                _ => {}
            }
        } else if id.name.as_str() == "Object"
            && let Some(ref targs) = g.targs
            && matches!(targs.arguments.len(), 1 | 2)
        {
            let (key, value) = if targs.arguments.len() == 2 {
                (targs.arguments[0].dupe(), targs.arguments[1].dupe())
            } else {
                (
                    types::Type::new(TypeInner::String {
                        loc: loc.dupe(),
                        comments: None,
                    }),
                    targs.arguments[0].dupe(),
                )
            };
            let indexer = types::object::Indexer {
                loc: loc.dupe(),
                id: Some(Identifier::new(IdentifierInner {
                    loc: key.loc().dupe(),
                    name: FlowSmolStr::new_inline("x"),
                    comments: None,
                })),
                key,
                value,
                static_: false,
                variance: None,
                optional: false,
                comments: None,
            };
            let obj_comments = g.comments.as_ref().map(|c| Syntax {
                leading: c.leading.dupe(),
                trailing: c.trailing.dupe(),
                internal: Arc::from([]),
            });
            return types::Type::new(TypeInner::Object {
                loc,
                inner: Arc::new(types::Object {
                    exact: false,
                    inexact: false,
                    properties: Arc::from([types::object::Property::Indexer(indexer)]),
                    separator: None,
                    comments: obj_comments,
                }),
            });
        }
    }
    types::Type::new(TypeInner::Generic {
        loc,
        inner: g.dupe(),
    })
}

// ***********
// * parsing *
// ***********

mod parser {
    use super::*;

    fn is_whitespace(c: char) -> bool {
        matches!(
            c,
            '\u{0009}'
                | '\u{000B}'
                | '\u{000C}'
                | '\u{0020}'
                | '\u{00A0}'
                | '\u{FEFF}'
                | '\u{1680}'
                | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
        )
    }

    fn is_line_terminator(c: char) -> bool {
        matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
    }

    fn is_identifier_char(c: char) -> bool {
        !c.is_whitespace() && !matches!(c, '[' | '.' | ']' | '=' | '{')
    }

    // Helpers

    fn empty() -> Jsdoc {
        Jsdoc {
            description: None,
            params: Params(vec![]),
            deprecated: None,
            type_tag: None,
            type_decl_tags: vec![],
            template_tags: vec![],
            no_export: false,
            implements_tags: vec![],
            readonly_tag: None,
            tag_text_end: (0, 0),
            unrecognized_tags: UnrecognizedTags(vec![]),
        }
    }

    fn trim_end(s: &str) -> &str {
        s.trim_end_matches([' ', '\x0C', '\n', '\r', '\t'])
    }

    fn trimmed_string_of_buffer(buffer: &str) -> &str {
        trim_end(buffer)
    }

    fn description_of_desc_buf(desc_buf: &str) -> Option<String> {
        let s = trimmed_string_of_buffer(desc_buf);
        if s.is_empty() {
            None
        } else {
            Some(s.to_owned())
        }
    }

    // like Base.List.Assoc.add, but maintains ordering differently:
    // - if k is already in the list, keeps it in that position and updates the value
    // - if k isn't in the list, adds it to the end
    fn add_assoc<K: PartialEq + Clone, V>(list: &mut Vec<(K, V)>, k: K, v: V) {
        for entry in list.iter_mut() {
            if entry.0 == k {
                entry.1 = v;
                return;
            }
        }
        list.push((k, v));
    }

    fn add_param(
        jsdoc: &mut Jsdoc,
        name: String,
        path: param::Path,
        description: Option<String>,
        optional: param::Optionality,
    ) {
        let old_param_infos: param::T = jsdoc
            .params
            .0
            .iter()
            .find(|(k, _)| k == &name)
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let mut new_param_infos = old_param_infos;
        add_assoc(
            &mut new_param_infos,
            path,
            param::Info {
                description,
                optional,
            },
        );
        add_assoc(&mut jsdoc.params.0, name, new_param_infos);
    }

    fn add_unrecognized_tag(jsdoc: &mut Jsdoc, name: String, description: Option<String>) {
        jsdoc.unrecognized_tags.0.push((name, description));
    }

    fn comment_has_star_margin(text: &str) -> bool {
        let mut lines = text.split('\n');
        // Skip first line.
        lines.next();
        let mut saw_non_empty = false;
        for raw_line in lines {
            let line = raw_line.trim_end_matches('\r');
            let trimmed = line.trim_start_matches(is_whitespace);
            if trimmed.is_empty() {
                continue;
            }
            saw_non_empty = true;
            if !trimmed.starts_with('*') {
                return false;
            }
        }
        saw_non_empty
    }

    // A char-by-char lexer state to mimic sedlex
    #[derive(Clone)]
    struct Lexer<'a> {
        chars: std::str::Chars<'a>,
        peeked: Option<Option<char>>,
        line: i32,
        column: i32,
        prev_was_cr: bool,
        has_star_margin: bool,
    }

    impl<'a> Lexer<'a> {
        fn new(s: &'a str) -> Self {
            Lexer {
                chars: s.chars(),
                peeked: None,
                line: 0,
                column: 0,
                prev_was_cr: false,
                has_star_margin: comment_has_star_margin(s),
            }
        }

        fn peek(&mut self) -> Option<char> {
            if self.peeked.is_none() {
                self.peeked = Some(self.chars.next());
            }
            self.peeked.unwrap()
        }

        fn next(&mut self) -> Option<char> {
            let ch = match self.peeked.take() {
                Some(c) => c,
                None => self.chars.next(),
            };
            if let Some(c) = ch {
                match c {
                    '\r' => {
                        self.line += 1;
                        self.column = 0;
                        self.prev_was_cr = true;
                    }
                    '\n' => {
                        if self.prev_was_cr {
                            self.prev_was_cr = false;
                        } else {
                            self.line += 1;
                            self.column = 0;
                        }
                    }
                    '\u{2028}' | '\u{2029}' => {
                        self.line += 1;
                        self.column = 0;
                        self.prev_was_cr = false;
                    }
                    _ => {
                        self.column += c.len_utf8() as i32;
                        self.prev_was_cr = false;
                    }
                }
            }
            ch
        }

        fn rest_after_peek(&self) -> &'a str {
            self.chars.as_str()
        }

        fn read_identifier(&mut self) -> String {
            let mut buf = String::new();
            while let Some(c) = self.peek() {
                if is_identifier_char(c) {
                    buf.push(c);
                    self.next();
                } else {
                    break;
                }
            }
            buf
        }
    }

    fn star_looks_like_wildcard(after_star: &str) -> bool {
        let trimmed = after_star.trim_start_matches(is_whitespace);
        match trimmed.chars().next() {
            None => true,
            Some(c) if is_line_terminator(c) => true,
            Some('|' | '&' | '}' | ')' | ',' | '>' | ']') => true,
            _ => false,
        }
    }

    enum BracedMode {
        Normal(usize),
        TemplateText,
    }

    fn skip_crlf_or_eol(lexer: &mut Lexer, first: char, mut out: Option<&mut String>) {
        lexer.next();
        if let Some(buf) = out.as_deref_mut() {
            buf.push(first);
        }
        if first == '\r' && lexer.peek() == Some('\n') {
            lexer.next();
            if let Some(buf) = out {
                buf.push('\n');
            }
        }
    }

    fn skip_line_margin(
        lexer: &mut Lexer,
        mut out: Option<&mut String>,
        strip_star: impl FnOnce(&Lexer) -> bool,
    ) {
        while let Some(ws) = lexer.peek() {
            if is_whitespace(ws) {
                lexer.next();
                if let Some(buf) = out.as_deref_mut() {
                    buf.push(ws);
                }
            } else {
                break;
            }
        }
        if lexer.peek() == Some('*') && strip_star(lexer) {
            lexer.next();
            if let Some(buf) = out {
                buf.push(' ');
            }
        }
    }

    /// Reads the body of a `{ ... }` JSDoc type expression with lexer positioned right after `{`.
    /// Replaces a single leading JSDoc `*` margin on continuation lines with a space so that
    /// tokens inside the returned string preserve their exact line and column positions.
    fn read_braced_type(lexer: &mut Lexer) -> Option<String> {
        let mut out = String::new();
        let mut stack = vec![BracedMode::Normal(1)];

        while let Some(c) = lexer.peek() {
            let in_template = matches!(stack.last(), Some(BracedMode::TemplateText));
            if is_line_terminator(c) {
                skip_crlf_or_eol(lexer, c, Some(&mut out));
                if !in_template {
                    skip_line_margin(lexer, Some(&mut out), |lexer| {
                        lexer.has_star_margin || !star_looks_like_wildcard(lexer.rest_after_peek())
                    });
                }
                continue;
            }

            if in_template {
                let ch = lexer.next()?;
                match ch {
                    '\\' => {
                        out.push(ch);
                        if let Some(next_ch) = lexer.next() {
                            out.push(next_ch);
                            if next_ch == '\r' && lexer.peek() == Some('\n') {
                                lexer.next();
                                out.push('\n');
                            }
                        }
                    }
                    '`' => {
                        out.push(ch);
                        stack.pop();
                    }
                    '$' if lexer.peek() == Some('{') => {
                        out.push(ch);
                        lexer.next();
                        out.push('{');
                        stack.push(BracedMode::Normal(1));
                    }
                    _ => out.push(ch),
                }
                continue;
            }

            match c {
                '\'' | '"' => {
                    let quote = lexer.next()?;
                    out.push(quote);
                    while let Some(sc) = lexer.peek() {
                        if is_line_terminator(sc) {
                            break;
                        }
                        lexer.next();
                        out.push(sc);
                        if sc == '\\' {
                            if let Some(next_ch) = lexer.next() {
                                out.push(next_ch);
                            }
                        } else if sc == quote {
                            break;
                        }
                    }
                }
                '`' => {
                    lexer.next();
                    out.push('`');
                    stack.push(BracedMode::TemplateText);
                }
                '/' if lexer.rest_after_peek().starts_with('/') => {
                    while let Some(lc) = lexer.peek() {
                        if is_line_terminator(lc) {
                            break;
                        }
                        lexer.next();
                        out.push(lc);
                    }
                }
                '{' => {
                    lexer.next();
                    out.push('{');
                    if let Some(BracedMode::Normal(depth)) = stack.last_mut() {
                        *depth += 1;
                    }
                }
                '}' => {
                    lexer.next();
                    let closed_top = if let Some(BracedMode::Normal(depth)) = stack.last_mut() {
                        *depth -= 1;
                        *depth == 0
                    } else {
                        false
                    };
                    if closed_top {
                        stack.pop();
                        if stack.is_empty() {
                            return Some(out);
                        }
                    }
                    out.push('}');
                }
                _ => {
                    lexer.next();
                    out.push(c);
                }
            }
        }
        None
    }

    // Parsing functions

    // `description`, `description_or_tag`, and `description_startline` are
    // helpers for parsing descriptions: a description is a possibly-multiline
    // string terminated by EOF or a new tag. The beginning of each line could
    // contain whitespace and asterisks, which are stripped out when parsing.
    fn description(desc_buf: &mut String, lexer: &mut Lexer) -> Option<String> {
        loop {
            match lexer.peek() {
                Some(c) if is_line_terminator(c) => {
                    lexer.next();
                    desc_buf.push(c);
                    if c == '\r' {
                        if let Some('\n') = lexer.peek() {
                            lexer.next();
                            desc_buf.push('\n');
                        }
                    }
                    return description_startline(desc_buf, lexer);
                }
                Some(c) => {
                    lexer.next();
                    desc_buf.push(c);
                }
                None => {
                    return description_of_desc_buf(desc_buf);
                }
            }
        }
    }

    fn description_or_tag(desc_buf: &mut String, lexer: &mut Lexer) -> Option<String> {
        let mut acc = 0;
        loop {
            match lexer.peek() {
                Some(c) if is_whitespace(c) => {
                    lexer.next();
                    acc += 1;
                }
                Some('@') => {
                    return description_of_desc_buf(desc_buf);
                }
                _ => {
                    break;
                }
            }
        }
        for _ in 0..acc {
            desc_buf.push(' ');
        }
        description(desc_buf, lexer)
    }

    fn description_startline(desc_buf: &mut String, lexer: &mut Lexer) -> Option<String> {
        loop {
            match lexer.peek() {
                Some('*') => {
                    lexer.next();
                    return description_or_tag(desc_buf, lexer);
                }
                Some(c) if is_whitespace(c) => {
                    lexer.next();
                }
                _ => {
                    return description_or_tag(desc_buf, lexer);
                }
            }
        }
    }

    fn param_path(lexer: &mut Lexer, path: param::Path) -> param::Path {
        match lexer.peek() {
            Some('[') => {
                lexer.next();
                if let Some(']') = lexer.peek() {
                    lexer.next();
                    param_path(lexer, param::Path::Element(Box::new(path)))
                } else {
                    // Not "[]", just return what we have
                    path
                }
            }
            Some('.') => {
                lexer.next();
                let member = lexer.read_identifier();
                if member.is_empty() {
                    return path;
                }
                param_path(lexer, param::Path::Member(Box::new(path), member))
            }
            _ => path,
        }
    }

    fn skip_tag(jsdoc: &mut Jsdoc, lexer: &mut Lexer) {
        loop {
            match lexer.peek() {
                Some('@') => {
                    return tag(jsdoc, lexer);
                }
                Some(_) => {
                    lexer.next();
                }
                None => return,
            }
        }
    }

    fn param_tag_description(
        jsdoc: &mut Jsdoc,
        name: String,
        path: param::Path,
        optional: param::Optionality,
        lexer: &mut Lexer,
    ) {
        let mut desc_buf = String::new();
        let desc = description(&mut desc_buf, lexer);
        add_param(jsdoc, name, path, desc, optional);
        tag(jsdoc, lexer);
    }

    fn param_tag_pre_description(
        jsdoc: &mut Jsdoc,
        name: String,
        path: param::Path,
        optional: param::Optionality,
        lexer: &mut Lexer,
    ) {
        loop {
            match lexer.peek() {
                Some(' ') => {
                    lexer.next();
                }
                Some('-') => {
                    lexer.next();
                    return param_tag_description(jsdoc, name, path, optional, lexer);
                }
                _ => {
                    return param_tag_description(jsdoc, name, path, optional, lexer);
                }
            }
        }
    }

    fn param_tag_optional_default(
        jsdoc: &mut Jsdoc,
        name: String,
        path: param::Path,
        lexer: &mut Lexer,
    ) {
        let mut def_buf = String::new();
        loop {
            match lexer.peek() {
                Some(']') => {
                    lexer.next();
                    return param_tag_pre_description(
                        jsdoc,
                        name,
                        path,
                        param::Optionality::OptionalWithDefault(def_buf),
                        lexer,
                    );
                }
                Some(c) => {
                    lexer.next();
                    def_buf.push(c);
                }
                None => {
                    return param_tag_pre_description(
                        jsdoc,
                        name,
                        path,
                        param::Optionality::OptionalWithDefault(def_buf),
                        lexer,
                    );
                }
            }
        }
    }

    fn param_tag_optional(jsdoc: &mut Jsdoc, lexer: &mut Lexer) {
        match lexer.peek() {
            Some(c) if is_identifier_char(c) => {
                let name = lexer.read_identifier();
                let path = param_path(lexer, param::Path::Name);
                match lexer.peek() {
                    Some(']') => {
                        lexer.next();
                        param_tag_pre_description(
                            jsdoc,
                            name,
                            path,
                            param::Optionality::Optional,
                            lexer,
                        );
                    }
                    Some('=') => {
                        lexer.next();
                        param_tag_optional_default(jsdoc, name, path, lexer);
                    }
                    _ => {
                        param_tag_pre_description(
                            jsdoc,
                            name,
                            path,
                            param::Optionality::Optional,
                            lexer,
                        );
                    }
                }
            }
            _ => {
                skip_tag(jsdoc, lexer);
            }
        }
    }

    fn param_tag_type(jsdoc: &mut Jsdoc, lexer: &mut Lexer) {
        if read_braced_type(lexer).is_some() {
            param_tag(jsdoc, lexer);
        }
    }

    fn param_tag(jsdoc: &mut Jsdoc, lexer: &mut Lexer) {
        loop {
            match lexer.peek() {
                Some(' ') => {
                    lexer.next();
                }
                Some('{') => {
                    lexer.next();
                    return param_tag_type(jsdoc, lexer);
                }
                Some('[') => {
                    lexer.next();
                    return param_tag_optional(jsdoc, lexer);
                }
                Some(c) if is_identifier_char(c) => {
                    let name = lexer.read_identifier();
                    let path = param_path(lexer, param::Path::Name);
                    return param_tag_pre_description(
                        jsdoc,
                        name,
                        path,
                        param::Optionality::NotOptional,
                        lexer,
                    );
                }
                _ => {
                    return skip_tag(jsdoc, lexer);
                }
            }
        }
    }

    fn type_tag(jsdoc: &mut Jsdoc, lexer: &mut Lexer) {
        let mut at_line_start = false;
        loop {
            match lexer.peek() {
                Some(c) if is_whitespace(c) => {
                    lexer.next();
                }
                Some(c) if is_line_terminator(c) => {
                    skip_crlf_or_eol(lexer, c, None);
                    skip_line_margin(lexer, None, |_| true);
                    at_line_start = true;
                }
                Some('{') => {
                    lexer.next();
                    let line_offset = lexer.line;
                    let column = lexer.column;
                    let raw = read_braced_type(lexer).unwrap_or_default();
                    jsdoc.type_tag = Some(TypeTag {
                        raw,
                        line_offset,
                        column,
                    });
                    let mut desc_buf = String::new();
                    description_or_tag(&mut desc_buf, lexer);
                    return tag(jsdoc, lexer);
                }
                next => {
                    jsdoc.type_tag = Some(TypeTag {
                        raw: String::new(),
                        line_offset: lexer.line,
                        column: lexer.column,
                    });
                    if !(at_line_start && next == Some('@')) {
                        let mut desc_buf = String::new();
                        description_or_tag(&mut desc_buf, lexer);
                    }
                    return tag(jsdoc, lexer);
                }
            }
        }
    }

    /// Skips whitespace and line breaks, along with the `*` margin of each new line.
    fn skip_whitespace_and_margins(lexer: &mut Lexer) {
        loop {
            match lexer.peek() {
                Some(c) if is_whitespace(c) => {
                    lexer.next();
                }
                Some(c) if is_line_terminator(c) => {
                    skip_crlf_or_eol(lexer, c, None);
                    skip_line_margin(lexer, None, |_| true);
                }
                _ => return,
            }
        }
    }

    /// Records `@typedef {Type} Name`, read by a lexer positioned right after the tag name. The
    /// typedef hides the `@type` and `@implements` tags before it.
    fn typedef_tag(jsdoc: &mut Jsdoc, lexer: &mut Lexer) -> bool {
        let templates = std::mem::take(&mut jsdoc.template_tags);
        let no_export = std::mem::take(&mut jsdoc.no_export);
        skip_whitespace_and_margins(lexer);
        if lexer.next() != Some('{') {
            return false;
        }
        let (line_offset, column) = (lexer.line, lexer.column);
        let Some(raw) = read_braced_type(lexer) else {
            return false;
        };
        let pos = (lexer.line, lexer.column);
        if pos > jsdoc.tag_text_end {
            jsdoc.tag_text_end = pos;
        }
        let type_ = TypeTag {
            raw,
            line_offset,
            column,
        };
        skip_whitespace_and_margins(lexer);
        let name = read_name(lexer);
        // A dotted name declares a namespace member, which is not supported.
        if name.raw.is_empty() || lexer.peek() == Some('.') {
            return false;
        }
        jsdoc.type_tag = None;
        jsdoc.implements_tags.clear();
        jsdoc.readonly_tag = None;
        jsdoc.type_decl_tags.push(TypeDeclTag::Typedef(TypedefTag {
            type_,
            name,
            templates,
            no_export,
        }));
        true
    }

    /// Reads a single `super {Type}`, `extends {Type}`, or `= {Type}` clause on `@opaque`.
    /// Returns:
    /// - `Ok(None)` without advancing `lexer` when no clause starts here.
    /// - `Ok(Some((rank, tag)))` where rank is `0` (`super`), `1` (`extends`), or `2` (`=`).
    /// - `Err(())` when a clause starts with `=` without `{` or has an unclosed `{`.
    fn read_next_opaque_clause(lexer: &mut Lexer) -> Result<Option<(u8, TypeTag)>, ()> {
        let mut probe = lexer.clone();
        skip_whitespace_and_margins(&mut probe);
        let (rank, require_brace) = if probe.peek() == Some('=') {
            probe.next();
            (2u8, true)
        } else {
            let word = read_name(&mut probe);
            match word.raw.as_str() {
                "super" => (0u8, false),
                "extends" => (1u8, false),
                _ => return Ok(None),
            }
        };
        skip_whitespace_and_margins(&mut probe);
        if probe.peek() != Some('{') {
            return if require_brace { Err(()) } else { Ok(None) };
        }
        probe.next();
        let (line_offset, column) = (probe.line, probe.column);
        let Some(raw) = read_braced_type(&mut probe) else {
            return Err(());
        };
        *lexer = probe;
        Ok(Some((
            rank,
            TypeTag {
                raw,
                line_offset,
                column,
            },
        )))
    }

    /// Records `@opaque Name [super {Lower}] [extends {Upper}] [= {Impl}]`, read by a lexer
    /// positioned right after the tag name. Like `@typedef`, it hides preceding `@type`,
    /// `@implements`, and `@readonly` tags.
    fn opaque_tag(jsdoc: &mut Jsdoc, lexer: &mut Lexer) -> bool {
        let templates = std::mem::take(&mut jsdoc.template_tags);
        let no_export = std::mem::take(&mut jsdoc.no_export);
        skip_whitespace_and_margins(lexer);
        let name = read_name(lexer);
        // Dotted names (`NS.Member`), inline generic syntax (`Box<T>`), and legacy colon bounds
        // (`Foo: {T}`) are not supported.
        if name.raw.is_empty() || matches!(lexer.peek(), Some('.' | '<' | ':')) {
            return false;
        }
        // Reject omitted name before `super {T}` or `extends {T}`.
        if matches!(name.raw.as_str(), "super" | "extends") {
            let mut probe = lexer.clone();
            skip_whitespace_and_margins(&mut probe);
            if probe.peek() == Some('{') {
                return false;
            }
        }
        let mut lower_bound = None;
        let mut upper_bound = None;
        let mut impl_type = None;
        let mut last_rank: Option<u8> = None;
        loop {
            match read_next_opaque_clause(lexer) {
                Ok(None) => break,
                Err(()) => return false,
                Ok(Some((rank, clause))) => {
                    // Advance `tag_text_end` past each closed `{...}` clause even if a later
                    // clause fails, so `@` tokens inside multiline template literals in earlier
                    // clauses cannot leak as standalone tags.
                    let pos = (lexer.line, lexer.column);
                    if pos > jsdoc.tag_text_end {
                        jsdoc.tag_text_end = pos;
                    }
                    if last_rank.is_some_and(|prev| rank <= prev) {
                        return false;
                    }
                    last_rank = Some(rank);
                    match rank {
                        0 => lower_bound = Some(clause),
                        1 => upper_bound = Some(clause),
                        2 => impl_type = Some(clause),
                        _ => return false,
                    }
                }
            }
        }
        jsdoc.type_tag = None;
        jsdoc.implements_tags.clear();
        jsdoc.readonly_tag = None;
        jsdoc.type_decl_tags.push(TypeDeclTag::Opaque(OpaqueTag {
            name,
            lower_bound,
            upper_bound,
            impl_type,
            templates,
            no_export,
        }));
        true
    }

    fn read_name(lexer: &mut Lexer) -> TypeTag {
        let (line_offset, column) = (lexer.line, lexer.column);
        let mut raw = String::new();
        while let Some(c) = lexer
            .peek()
            .filter(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        {
            raw.push(c);
            lexer.next();
        }
        TypeTag {
            raw,
            line_offset,
            column,
        }
    }

    fn skip_whitespace(lexer: &mut Lexer) {
        while lexer.peek().is_some_and(is_whitespace) {
            lexer.next();
        }
    }

    /// Records `@template {Constraint} T, U`, read by a lexer positioned right after the tag
    /// name, for the next `@typedef`.
    fn template_tag(jsdoc: &mut Jsdoc, lexer: &mut Lexer) -> bool {
        skip_whitespace_and_margins(lexer);
        let constraint = if lexer.peek() == Some('{') {
            lexer.next();
            let (line_offset, column) = (lexer.line, lexer.column);
            let Some(raw) = read_braced_type(lexer) else {
                return false;
            };
            let pos = (lexer.line, lexer.column);
            if pos > jsdoc.tag_text_end {
                jsdoc.tag_text_end = pos;
            }
            Some(TypeTag {
                raw,
                line_offset,
                column,
            })
        } else {
            None
        };
        let mut params = vec![];
        loop {
            skip_whitespace_and_margins(lexer);
            let Some(param) = template_param(lexer) else {
                break;
            };
            params.push(param);
            skip_whitespace_and_margins(lexer);
            if lexer.peek() != Some(',') {
                break;
            }
            lexer.next();
        }
        if params.is_empty() {
            return false;
        }
        jsdoc.template_tags.push(TemplateTag { constraint, params });
        true
    }

    fn template_param(lexer: &mut Lexer) -> Option<TemplateParam> {
        let bracketed = lexer.peek() == Some('[');
        if bracketed {
            lexer.next();
            skip_whitespace(lexer);
        }
        let modifier_rank = |name: &TypeTag| {
            ["const", "in", "out"]
                .iter()
                .position(|modifier| *modifier == name.raw)
        };
        let mut modifiers: Vec<TypeTag> = vec![];
        let name = loop {
            let name = read_name(lexer);
            if name.raw.is_empty() {
                return None;
            }
            let mut after = lexer.clone();
            skip_whitespace(&mut after);
            let Some(rank) = modifier_rank(&name) else {
                break name;
            };
            if read_name(&mut after.clone()).raw.is_empty() {
                break name;
            }
            // Modifiers are written once each, in TypeScript's order.
            if modifiers.last().and_then(modifier_rank) >= Some(rank) {
                return None;
            }
            *lexer = after;
            modifiers.push(name);
        };
        let default = if bracketed {
            skip_whitespace(lexer);
            match lexer.next()? {
                ']' => None,
                '=' => {
                    let (line_offset, column) = (lexer.line, lexer.column);
                    Some(TypeTag {
                        raw: read_template_default(lexer)?,
                        line_offset,
                        column,
                    })
                }
                _ => return None,
            }
        } else {
            None
        };
        Some(TemplateParam {
            modifiers,
            name,
            default,
        })
    }

    /// Reads the default of `[T=Default]` up to its closing `]`, with the lexer right after `=`.
    fn read_template_default(lexer: &mut Lexer) -> Option<String> {
        let mut out = String::new();
        let mut depth = 0usize;
        let mut quote = None;
        while let Some(c) = lexer.peek() {
            if is_line_terminator(c) {
                skip_crlf_or_eol(lexer, c, Some(&mut out));
                if quote != Some('`') {
                    skip_line_margin(lexer, Some(&mut out), |lexer| {
                        lexer.has_star_margin || !star_looks_like_wildcard(lexer.rest_after_peek())
                    });
                }
                continue;
            }
            lexer.next();
            out.push(c);
            match (quote, c) {
                (Some(_), '\\') => {
                    if let Some(escaped) = lexer.next() {
                        out.push(escaped);
                    }
                }
                (Some(q), _) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '\'' | '"' | '`') => quote = Some(c),
                (None, ']') if depth == 0 => {
                    out.pop();
                    return Some(out);
                }
                (None, '[' | '{' | '(') => depth += 1,
                (None, ']' | '}' | ')') => depth = depth.saturating_sub(1),
                (None, _) => {}
            }
        }
        None
    }

    /// Records `@implements {Type}` or `@implements Type`, read by a lexer positioned right after
    /// the tag name.
    fn implements_tag(jsdoc: &mut Jsdoc, lexer: &mut Lexer) -> bool {
        skip_whitespace_and_margins(lexer);
        let tag = if lexer.peek() == Some('{') {
            lexer.next();
            let (line_offset, column) = (lexer.line, lexer.column);
            let Some(raw) = read_braced_type(lexer) else {
                return false;
            };
            TypeTag {
                raw,
                line_offset,
                column,
            }
        } else {
            let (line_offset, column) = (lexer.line, lexer.column);
            let raw = read_unbraced_type_ref(lexer);
            if raw.is_empty() {
                return false;
            }
            TypeTag {
                raw,
                line_offset,
                column,
            }
        };
        jsdoc.implements_tags.push(tag);
        true
    }

    /// Reads an unbraced type reference (`Foo`, `Ns.Foo`, `Foo<Bar, Baz>`) up to whitespace or
    /// line break outside angle brackets.
    fn read_unbraced_type_ref(lexer: &mut Lexer) -> String {
        let mut out = String::new();
        let mut depth = 0usize;
        let mut quote = None;
        while let Some(c) = lexer.peek() {
            if is_line_terminator(c) {
                if depth == 0 && quote.is_none() {
                    break;
                }
                skip_crlf_or_eol(lexer, c, Some(&mut out));
                if quote != Some('`') {
                    skip_line_margin(lexer, Some(&mut out), |lexer| {
                        lexer.has_star_margin || !star_looks_like_wildcard(lexer.rest_after_peek())
                    });
                }
                continue;
            }
            if depth == 0 && quote.is_none() && is_whitespace(c) {
                break;
            }
            lexer.next();
            out.push(c);
            match (quote, c) {
                (Some(_), '\\') => {
                    if let Some(escaped) = lexer.next() {
                        out.push(escaped);
                    }
                }
                (Some(q), _) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '\'' | '"' | '`') => quote = Some(c),
                (None, '<' | '(' | '{' | '[') => depth += 1,
                (None, '>' | ')' | '}' | ']') => depth = depth.saturating_sub(1),
                (None, _) => {}
            }
        }
        out
    }

    /// Reads a parsed tag's text up to `end_pos` (preserving hover docs while skipping any `@`
    /// inside the tag's own syntax), then continues with `description_or_tag` so a same-line
    /// following `@tag` is still recognized.
    fn read_tag_description_until(lexer: &mut Lexer, end_pos: (i32, i32)) -> Option<String> {
        let mut desc_buf = String::new();
        while (lexer.line, lexer.column) < end_pos {
            match lexer.peek() {
                Some(c) if is_line_terminator(c) => {
                    skip_crlf_or_eol(lexer, c, Some(&mut desc_buf));
                    while (lexer.line, lexer.column) < end_pos
                        && lexer.peek().is_some_and(is_whitespace)
                    {
                        lexer.next();
                    }
                    if (lexer.line, lexer.column) < end_pos && lexer.peek() == Some('*') {
                        lexer.next();
                    }
                }
                Some(c) => {
                    lexer.next();
                    desc_buf.push(c);
                }
                None => break,
            }
        }
        description_or_tag(&mut desc_buf, lexer)
    }

    fn description_tag(jsdoc: &mut Jsdoc, lexer: &mut Lexer) {
        let mut desc_buf = String::new();
        let desc = description(&mut desc_buf, lexer);
        jsdoc.description = desc;
        tag(jsdoc, lexer);
    }

    fn deprecated_tag(jsdoc: &mut Jsdoc, lexer: &mut Lexer) {
        let mut deprecated_tag_buf = String::new();
        let deprecated = Some(description(&mut deprecated_tag_buf, lexer).unwrap_or_default());
        jsdoc.deprecated = deprecated;
        tag(jsdoc, lexer);
    }

    fn unrecognized_tag(jsdoc: &mut Jsdoc, name: String, lexer: &mut Lexer) {
        let mut desc_buf = String::new();
        let desc = description(&mut desc_buf, lexer);
        add_unrecognized_tag(jsdoc, name, desc);
        tag(jsdoc, lexer);
    }

    fn tag(jsdoc: &mut Jsdoc, lexer: &mut Lexer) {
        // The caller (description_or_tag) already detected '@' but didn't consume it.
        // We need to consume '@' first.
        match lexer.peek() {
            Some('@') => {
                lexer.next();
            }
            _ => {
                // No more tags
                return;
            }
        }
        let (tag_line, tag_col) = (lexer.line, lexer.column);
        let name = lexer.read_identifier();
        match name.as_str() {
            "param" | "arg" | "argument" => {
                param_tag(jsdoc, lexer);
            }
            "type" => {
                if (tag_line, tag_col) >= jsdoc.tag_text_end {
                    type_tag(jsdoc, lexer);
                } else {
                    unrecognized_tag(jsdoc, name, lexer);
                }
            }
            // The tags stay among the unrecognized ones, which documentation displays.
            "typedef" | "opaque" | "template" | "implements" => {
                if (tag_line, tag_col) >= jsdoc.tag_text_end {
                    let mut tag_lexer = lexer.clone();
                    let parsed = match name.as_str() {
                        "typedef" => typedef_tag(jsdoc, &mut tag_lexer),
                        "opaque" => opaque_tag(jsdoc, &mut tag_lexer),
                        "template" => template_tag(jsdoc, &mut tag_lexer),
                        "implements" => implements_tag(jsdoc, &mut tag_lexer),
                        _ => false,
                    };
                    if parsed {
                        let end_pos = (tag_lexer.line, tag_lexer.column);
                        jsdoc.tag_text_end = end_pos;
                        let desc = read_tag_description_until(lexer, end_pos);
                        add_unrecognized_tag(jsdoc, name, desc);
                        tag(jsdoc, lexer);
                        return;
                    }
                }
                unrecognized_tag(jsdoc, name, lexer);
            }
            "readonly" => {
                if (tag_line, tag_col) >= jsdoc.tag_text_end {
                    jsdoc.readonly_tag = Some(TypeTag {
                        raw: name.clone(),
                        line_offset: tag_line,
                        column: tag_col,
                    });
                }
                let mut desc_buf = String::new();
                let desc = description_or_tag(&mut desc_buf, lexer);
                add_unrecognized_tag(jsdoc, name, desc);
                tag(jsdoc, lexer);
            }
            "flow-no-export" => {
                if (tag_line, tag_col) >= jsdoc.tag_text_end
                    && lexer
                        .peek()
                        .is_none_or(|c| is_whitespace(c) || is_line_terminator(c))
                {
                    jsdoc.no_export = true;
                }
                let mut desc_buf = String::new();
                let desc = description_or_tag(&mut desc_buf, lexer);
                add_unrecognized_tag(jsdoc, name, desc);
                tag(jsdoc, lexer);
            }
            "description" | "desc" => {
                description_tag(jsdoc, lexer);
            }
            "deprecated" => {
                deprecated_tag(jsdoc, lexer);
            }
            _ if !name.is_empty() => {
                unrecognized_tag(jsdoc, name, lexer);
            }
            _ => {
                skip_tag(jsdoc, lexer);
            }
        }
    }

    pub fn initial(text: &str) -> Option<Jsdoc> {
        let mut lexer = Lexer::new(text);
        match lexer.next() {
            Some('*') => {}
            _ => return None,
        }
        match lexer.peek() {
            Some('*') => return None,
            _ => {}
        }
        let mut desc_buf = String::new();
        let desc = description_or_tag(&mut desc_buf, &mut lexer);
        let mut jsdoc = empty();
        jsdoc.description = desc;
        tag(&mut jsdoc, &mut lexer);
        Some(jsdoc)
    }
}

pub fn parse(text: &str) -> Option<Jsdoc> {
    parser::initial(text)
}

/// find and parse the last jsdoc-containing comment in the list if exists
pub fn of_comments<M: Dupe, T: Dupe>(comments: Option<&ast::Syntax<M, T>>) -> Option<(M, Jsdoc)> {
    fn of_comment<M: Dupe>(comment: &ast::Comment<M>) -> Option<(M, Jsdoc)> {
        match comment.kind {
            ast::CommentKind::Block => parse(&comment.text).map(|d| (comment.loc.dupe(), d)),
            ast::CommentKind::Line => None,
        }
    }

    fn of_comment_list<M: Dupe>(comments: &[ast::Comment<M>]) -> Option<(M, Jsdoc)> {
        match comments {
            [] => None,
            [c, cs @ ..] => match of_comment_list(cs) {
                some @ Some(_) => some,
                None => of_comment(c),
            },
        }
    }

    let syntax = comments?;
    of_comment_list(&syntax.leading)
}

/// Find and parse the last JSDoc block comment carrying a `@type` tag, or a `@typedef` / `@opaque`
/// tag, which hides the `@type` tags before it.
pub fn find_last_type_tag<M: Dupe>(comments: &[ast::Comment<M>]) -> Option<(&M, Jsdoc)> {
    comments.iter().rev().find_map(|c| {
        if c.kind != ast::CommentKind::Block {
            return None;
        }
        let doc = parse(&c.text)?;
        if doc.type_tag().is_none() && doc.type_decl_tags().is_empty() {
            return None;
        }
        Some((&c.loc, doc))
    })
}

#[cfg(test)]
mod implements_tests {
    use super::*;
    use crate::file_key::FileKey;
    use crate::loc::Position;

    fn dummy_loc() -> Loc {
        Loc {
            source: Some(FileKey::source_file_of_absolute("/test.js")),
            start: Position { line: 1, column: 0 },
            end: Position {
                line: 1,
                column: 80,
            },
        }
    }

    #[test]
    fn parses_braced_and_unbraced_implements() {
        let doc = parse("*\n * @implements {Foo}\n * @implements Bar<number>\n ").unwrap();
        let impls = doc.parse_implements(&dummy_loc()).unwrap();
        assert_eq!(impls.interfaces.len(), 2);
        assert!(impls.interfaces[0].targs.is_none());
        assert!(impls.interfaces[1].targs.is_some());
    }

    #[test]
    fn parses_same_line_multiple_implements_and_typedef() {
        let doc = parse("* @implements {Foo} @implements {Bar} ").unwrap();
        let impls = doc.parse_implements(&dummy_loc()).unwrap();
        assert_eq!(impls.interfaces.len(), 2);

        let doc2 = parse("* @typedef {{a: number}} A @implements {A} ").unwrap();
        assert_eq!(doc2.type_decl_tags().len(), 1);
        assert_eq!(doc2.implements_tags().len(), 1);
    }

    #[test]
    fn unclosed_brace_does_not_swallow_following_tags() {
        let doc = parse("*\n * @implements {Unclosed\n * @implements {Foo}\n ").unwrap();
        let impls = doc.parse_implements(&dummy_loc()).unwrap();
        assert_eq!(impls.interfaces.len(), 1);
    }

    #[test]
    fn type_tag_inside_multiline_template_arg_is_not_parsed() {
        let doc = parse("*\n * @implements {Box<`\n * @type {string}\n * `>}\n ").unwrap();
        assert!(doc.parse_implements(&dummy_loc()).is_some());
        assert!(doc.type_tag().is_none());
    }

    #[test]
    fn rejects_inline_import_implements() {
        let doc = parse("* @implements {import('./m').Foo} ").unwrap();
        assert!(doc.parse_implements(&dummy_loc()).is_none());
    }

    #[test]
    fn typedef_hides_preceding_implements() {
        let doc = parse("*\n * @implements {Foo}\n * @typedef {{a: number}} A\n ").unwrap();
        assert!(doc.implements_tags().is_empty());
        assert!(doc.parse_implements(&dummy_loc()).is_none());
    }

    #[test]
    fn typedef_followed_by_implements_keeps_both() {
        let doc = parse("*\n * @typedef {{a: number}} A\n * @implements {A}\n ").unwrap();
        assert_eq!(doc.type_decl_tags().len(), 1);
        assert_eq!(doc.implements_tags().len(), 1);
        assert!(doc.parse_implements(&dummy_loc()).is_some());
    }

    #[test]
    fn parses_opaque_forms_and_edge_cases() {
        let doc = parse(
            "*\n \
             * @opaque Token\n \
             * @opaque Frag extends {import('relay-runtime').FragmentType}\n \
             * @opaque ID super {'a'} extends {string} = {string}\n \
             * @template {string} K\n \
             * @template [out V=number]\n \
             * @opaque Handle extends {Base<K, V>}\n \
             ",
        )
        .unwrap();
        let decls = doc.parse_type_decls(&dummy_loc());
        assert_eq!(decls.len(), 4);
        match &decls[0] {
            TypeDecl::Opaque(o) => {
                assert_eq!(o.id.name.as_str(), "Token");
                assert!(o.lower_bound.is_none());
                assert!(o.upper_bound.is_none());
                assert!(o.impl_type.is_none());
                assert!(o.tparams.is_none());
            }
            _ => panic!("expected opaque"),
        }
        match &decls[1] {
            TypeDecl::Opaque(o) => {
                assert_eq!(o.id.name.as_str(), "Frag");
                assert!(o.lower_bound.is_none());
                assert!(o.upper_bound.is_some());
                assert!(o.impl_type.is_none());
            }
            _ => panic!("expected opaque"),
        }
        match &decls[2] {
            TypeDecl::Opaque(o) => {
                assert_eq!(o.id.name.as_str(), "ID");
                assert!(o.lower_bound.is_some());
                assert!(o.upper_bound.is_some());
                assert!(o.impl_type.is_some());
            }
            _ => panic!("expected opaque"),
        }
        match &decls[3] {
            TypeDecl::Opaque(o) => {
                assert_eq!(o.id.name.as_str(), "Handle");
                assert_eq!(o.tparams.as_ref().unwrap().params.len(), 2);
                assert!(o.upper_bound.is_some());
                assert!(o.impl_type.is_none());
            }
            _ => panic!("expected opaque"),
        }

        // Description starting with `super`/`extends`/`=` without `{` is not treated as a clause.
        let desc_doc = parse("* @opaque Foo super cool type ").unwrap();
        let desc_decls = desc_doc.parse_type_decls(&dummy_loc());
        assert_eq!(desc_decls.len(), 1);
        assert!(matches!(
            &desc_decls[0],
            TypeDecl::Opaque(o) if o.id.name.as_str() == "Foo" && o.lower_bound.is_none()
        ));

        // Misordered and duplicate clauses are rejected.
        for bad in [
            "* @opaque Bad extends {string} super {'a'} ",
            "* @opaque Bad = {string} extends {number} ",
            "* @opaque Bad = {number} super {string} ",
            "* @opaque Bad super {'a'} super {string} ",
            "* @opaque Bad extends {string} extends {number} ",
            "* @opaque Bad = {string} = {number} ",
            "* @opaque Box<T> = {Array<T>} ",
            "* @opaque Legacy: {string} ",
            "* @opaque NoBrace = string ",
            "* @opaque extends {string} ",
            "* @opaque super {'a'} ",
        ] {
            assert!(
                parse(bad).unwrap().type_decl_tags().is_empty(),
                "should reject: {bad}"
            );
        }

        // Unclosed brace does not swallow a following tag, and earlier closed clauses do not leak
        // `@`-tags inside multiline template literals.
        let unclosed = parse("*\n * @opaque Broken extends {Unclosed\n * @opaque Good\n ").unwrap();
        assert_eq!(unclosed.parse_type_decls(&dummy_loc()).len(), 1);

        let no_leak = parse(
            "*\n \
             * @opaque BrokenTpl super {`\n \
             * @opaque LeakedOp = {number}\n \
             * @type {number}\n \
             * `} = {Unclosed\n \
             * @opaque AfterGood\n \
             ",
        )
        .unwrap();
        assert!(no_leak.type_tag().is_none());
        let no_leak_decls = no_leak.parse_type_decls(&dummy_loc());
        assert_eq!(no_leak_decls.len(), 1);
        assert!(matches!(
            &no_leak_decls[0],
            TypeDecl::Opaque(o) if o.id.name.as_str() == "AfterGood"
        ));

        // `@opaque` hides preceding `@type`, `@implements`, and `@readonly`, and preserves following tags.
        let hidden =
            parse("*\n * @readonly\n * @type {string}\n * @implements {Foo}\n * @opaque Hidden\n ")
                .unwrap();
        assert!(hidden.type_tag().is_none());
        assert!(hidden.implements_tags().is_empty());
        assert!(!hidden.is_readonly());
        assert_eq!(hidden.type_decl_tags().len(), 1);

        let same_line = parse("* @opaque SameLine @type {SameLine} ").unwrap();
        assert_eq!(same_line.type_decl_tags().len(), 1);
        assert!(same_line.parse_type(&dummy_loc()).is_some());

        // Tag inside template literal bound is not parsed as a separate tag.
        let in_template =
            parse("*\n * @opaque Outer extends {`\n * @opaque Inner\n * `}\n ").unwrap();
        assert_eq!(in_template.parse_type_decls(&dummy_loc()).len(), 1);
    }

    #[test]
    fn parses_readonly_single_and_multiline_with_type() {
        let doc1 = parse("* @readonly @type {number} ").unwrap();
        assert!(doc1.is_readonly());
        assert!(doc1.parse_type(&dummy_loc()).is_some());

        let doc2 = parse("* @type {number} @readonly ").unwrap();
        assert!(doc2.is_readonly());
        assert!(doc2.parse_type(&dummy_loc()).is_some());

        let doc3 = parse("*\n * @readonly\n * @type {string}\n ").unwrap();
        assert!(doc3.is_readonly());
        assert!(doc3.parse_type(&dummy_loc()).is_some());

        let doc4 = parse("*\n * @readonly\n * @typedef {{a: number}} A\n ").unwrap();
        assert!(!doc4.is_readonly());

        let doc5 = parse("* @type @readonly ").unwrap();
        assert!(doc5.is_readonly());
    }

    #[test]
    fn parses_flow_no_export_on_typedef_and_opaque() {
        // Same-line and multiline, before or after `@template`, scoped to the next declaration.
        let doc = parse(
            "*\n \
             * @flow-no-export @typedef {number} PrivA\n \
             * @typedef {string} PubB\n \
             * @flow-no-export\n \
             * @template T\n \
             * @typedef {Array<T>} PrivC\n \
             * @template U\n \
             * @flow-no-export\n \
             * @opaque PrivD extends {U}\n \
             * @opaque PubE = {number}\n \
             * @flow-no-export\n \
             ",
        )
        .unwrap();
        let decls = doc.parse_type_decls(&dummy_loc());
        assert_eq!(decls.len(), 5);
        assert!(matches!(&decls[0], TypeDecl::Typedef(t) if t.id.name == "PrivA" && t.no_export));
        assert!(matches!(&decls[1], TypeDecl::Typedef(t) if t.id.name == "PubB" && !t.no_export));
        assert!(matches!(&decls[2], TypeDecl::Typedef(t) if t.id.name == "PrivC" && t.no_export));
        assert!(matches!(&decls[3], TypeDecl::Opaque(o) if o.id.name == "PrivD" && o.no_export));
        assert!(matches!(&decls[4], TypeDecl::Opaque(o) if o.id.name == "PubE" && !o.no_export));

        // `@flow-no-export` inside a multiline template literal is ignored.
        let in_tpl = parse(
            "*\n \
             * @typedef {`\n \
             * @flow-no-export\n \
             * `} TplA\n \
             * @typedef {number} PubAfterTpl\n \
             ",
        )
        .unwrap();
        let in_tpl_decls = in_tpl.parse_type_decls(&dummy_loc());
        assert_eq!(in_tpl_decls.len(), 2);
        assert!(matches!(
            &in_tpl_decls[1],
            TypeDecl::Typedef(t) if t.id.name == "PubAfterTpl" && !t.no_export
        ));

        // Malformed declaration still consumes pending `@flow-no-export` so it does not leak.
        let malformed = parse(
            "*\n \
             * @flow-no-export\n \
             * @typedef {Unclosed\n \
             * @typedef {number} PubAfterBad\n \
             ",
        )
        .unwrap();
        let malformed_decls = malformed.parse_type_decls(&dummy_loc());
        assert_eq!(malformed_decls.len(), 1);
        assert!(matches!(
            &malformed_decls[0],
            TypeDecl::Typedef(t) if t.id.name == "PubAfterBad" && !t.no_export
        ));

        // Trailing `@flow-no-export` does not retroactively modify an earlier `@typedef`.
        let trailing = parse("* @typedef {number} PubFirst @flow-no-export ").unwrap();
        let trailing_decls = trailing.parse_type_decls(&dummy_loc());
        assert_eq!(trailing_decls.len(), 1);
        assert!(matches!(
            &trailing_decls[0],
            TypeDecl::Typedef(t) if t.id.name == "PubFirst" && !t.no_export
        ));

        // `@flow-no-export` inside a failed `@typedef` or `@template` constraint does not leak.
        let failed_typedef = parse(
            "*\n \
             * @typedef {`\n \
             * @flow-no-export\n \
             * `} NS.Member\n \
             * @typedef {number} PubAfterFailedTypedef\n \
             ",
        )
        .unwrap();
        let failed_typedef_decls = failed_typedef.parse_type_decls(&dummy_loc());
        assert_eq!(failed_typedef_decls.len(), 1);
        assert!(matches!(
            &failed_typedef_decls[0],
            TypeDecl::Typedef(t) if t.id.name == "PubAfterFailedTypedef" && !t.no_export
        ));

        let failed_template = parse(
            "*\n \
             * @template {`\n \
             * @flow-no-export\n \
             * `}\n \
             * @typedef {number} PubAfterFailedTemplate\n \
             ",
        )
        .unwrap();
        let failed_template_decls = failed_template.parse_type_decls(&dummy_loc());
        assert_eq!(failed_template_decls.len(), 1);
        assert!(matches!(
            &failed_template_decls[0],
            TypeDecl::Typedef(t) if t.id.name == "PubAfterFailedTemplate" && !t.no_export
        ));

        // Parameterized / delimiter-suffixed tags do not trigger `@flow-no-export`.
        for not_flag in [
            "*\n * @flow-no-export=false\n * @typedef {number} A\n ",
            "*\n * @flow-no-export.foo\n * @typedef {number} A\n ",
            "*\n * @flow-no-export[0]\n * @typedef {number} A\n ",
            "*\n * @flow-no-export{x}\n * @typedef {number} A\n ",
        ] {
            let decls = parse(not_flag).unwrap().parse_type_decls(&dummy_loc());
            assert_eq!(decls.len(), 1, "expected 1 decl for: {not_flag}");
            assert!(
                matches!(&decls[0], TypeDecl::Typedef(t) if !t.no_export),
                "should not set no_export for: {not_flag}"
            );
        }
    }
}
