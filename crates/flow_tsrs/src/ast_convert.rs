/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Converts Flow's already-parsed `flow_parser::ast::Program<Loc, Loc>` directly into a bound
//! `tsrs_ast::SourceFile` with exact UTF-8 byte-offset `TextRange`s (reusing `flow_parser`,
//! never calling `tsrs_parser`).

use std::cell::Cell;
use std::ops::Deref;

use flow_parser::ast;
use flow_parser::ast::VariableKind;
use flow_parser::ast::VarianceKind;
use flow_parser::ast::class;
use flow_parser::ast::expression;
use flow_parser::ast::function;
use flow_parser::ast::jsx;
use flow_parser::ast::pattern;
use flow_parser::ast::statement;
use flow_parser::ast::types;
use flow_parser::loc::Loc;
use tsrs_ast::Kind;
use tsrs_ast::ModifierList;
use tsrs_ast::Node;
use tsrs_ast::NodeFactory;
use tsrs_ast::NodeFlags;
use tsrs_ast::NodeList;
use tsrs_ast::SourceFile;
use tsrs_ast::SourceFileMetaData;
use tsrs_ast::SourceFileParseOptions;
use tsrs_ast::TokenFlags;
use tsrs_core::CompilerOptions;
use tsrs_core::P;
use tsrs_core::ScriptKind;
use tsrs_core::TextRange;
use tsrs_core::alloc_str;

use crate::compute_line_starts;
use crate::loc_to_range;
use crate::program::finish_and_bind_source_file;
use crate::program::is_declaration_file_name;
use crate::program::normalize_tsrs_file_name;
use crate::program::scan_comment_directives;
use crate::program::script_kind_for_file_name;
use crate::program::tsrs_path_of;

pub fn convert_flow_program_to_source_file(
    file_name: &str,
    source_text: &str,
    program: &ast::Program<Loc, Loc>,
    compiler_options: &CompilerOptions,
) -> P<SourceFile> {
    let norm_name = normalize_tsrs_file_name(file_name);
    let path = tsrs_path_of(&norm_name);
    let script_kind = script_kind_for_file_name(&norm_name);
    let is_dts = is_declaration_file_name(&norm_name);
    let meta = SourceFileMetaData::default();
    let ext_opts = tsrs_ast::get_external_module_indicator_options(&path, compiler_options, &meta);
    let parse_opts = SourceFileParseOptions {
        file_name: norm_name,
        path,
        external_module_indicator_options: ext_opts,
        ..Default::default()
    };

    let line_starts = compute_line_starts(source_text);
    let text_len = source_text.len() as u32;
    let arena_text = alloc_str(source_text);
    let conv = AstConverter {
        f: NodeFactory::default(),
        line_starts: &line_starts,
        text_len,
        source_text,
        is_ts_file: matches!(script_kind, ScriptKind::TS | ScriptKind::TSX),
        has_dynamic_import: Cell::new(false),
        has_import_meta: Cell::new(false),
    };

    let stmts = conv.convert_statement_list(&program.statements);
    let stmt_list = conv.node_list_with_range(stmts, TextRange::new(0, text_len));
    let eof = conv.f.new_token(Kind::EndOfFile);
    eof.set_loc(TextRange::new(text_len, text_len));

    let sf_node = conv
        .f
        .new_source_file(parse_opts.clone(), arena_text, stmt_list, eof);
    let comment_directives = scan_comment_directives(source_text);
    let mut extra_flags = NodeFlags::None;
    if conv.has_dynamic_import.get() {
        extra_flags |= NodeFlags::PossiblyContainsDynamicImport;
    }
    if conv.has_import_meta.get() {
        extra_flags |= NodeFlags::PossiblyContainsImportMeta;
    }

    finish_and_bind_source_file(
        sf_node,
        script_kind,
        is_dts,
        extra_flags,
        &parse_opts,
        comment_directives,
    )
}

struct AstConverter<'a> {
    f: NodeFactory,
    line_starts: &'a [u32],
    text_len: u32,
    source_text: &'a str,
    is_ts_file: bool,
    has_dynamic_import: Cell<bool>,
    has_import_meta: Cell<bool>,
}

impl<'a> AstConverter<'a> {
    fn range(&self, loc: &Loc) -> TextRange {
        loc_to_range(self.line_starts, self.text_len, loc)
    }

    fn with_loc(&self, node: P<Node>, loc: &Loc) -> P<Node> {
        node.set_loc(self.range(loc));
        node
    }

    fn has_declare_keyword(&self, loc: &Loc) -> bool {
        let r = self.range(loc);
        let start = r.pos().source_offset().unwrap_or(0) as usize;
        if start >= self.source_text.len() || !self.source_text.is_char_boundary(start) {
            return false;
        }
        let mut s = &self.source_text[start..];
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix("export") {
            if rest.starts_with(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$') {
                s = rest.trim_start();
            }
        }
        if let Some(rest) = s.strip_prefix("default") {
            if rest.starts_with(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$') {
                s = rest.trim_start();
            }
        }
        if let Some(rest) = s.strip_prefix("declare") {
            return rest.is_empty()
                || rest.starts_with(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$');
        }
        false
    }

    fn source_has_keyword_prefix(&self, loc: &Loc, kw: &str) -> bool {
        let r = self.range(loc);
        let start = r.pos().source_offset().unwrap_or(0) as usize;
        if start >= self.source_text.len() || !self.source_text.is_char_boundary(start) {
            return false;
        }
        let s = self.source_text[start..].trim_start();
        if let Some(rest) = s.strip_prefix(kw) {
            rest.is_empty()
                || rest.starts_with(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$')
        } else {
            false
        }
    }

    fn has_accessor_modifier(&self, prop_loc: &Loc, key_loc: &Loc) -> bool {
        let pstart = self.range(prop_loc).pos().source_offset().unwrap_or(0) as usize;
        let kstart = self.range(key_loc).pos().source_offset().unwrap_or(0) as usize;
        if pstart >= kstart
            || kstart > self.source_text.len()
            || !self.source_text.is_char_boundary(pstart)
            || !self.source_text.is_char_boundary(kstart)
        {
            return false;
        }
        let prefix = &self.source_text[pstart..kstart];
        prefix
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$')
            .any(|tok| tok == "accessor")
    }

    fn node_list(&self, nodes: Vec<P<Node>>) -> P<NodeList> {
        let range = match (nodes.first(), nodes.last()) {
            (Some(first), Some(last)) => {
                let start = first.pos().source_offset().unwrap_or(0);
                let end = last.end().source_offset().unwrap_or(start).max(start);
                TextRange::new(start, end)
            }
            _ => TextRange::synthetic(),
        };
        let list = self.f.new_node_list(nodes);
        list.loc.set(range);
        list
    }

    fn node_list_with_range(&self, nodes: Vec<P<Node>>, range: TextRange) -> P<NodeList> {
        let clamped = if let (Some(p), Some(e)) =
            (range.pos().source_offset(), range.end().source_offset())
        {
            TextRange::new(p, e.max(p))
        } else {
            range
        };
        let list = self.f.new_node_list(nodes);
        list.loc.set(clamped);
        list
    }

    fn opt_node_list(&self, nodes: Vec<P<Node>>) -> Option<P<NodeList>> {
        if nodes.is_empty() {
            None
        } else {
            Some(self.node_list(nodes))
        }
    }

    fn modifiers(&self, kinds: &[Kind]) -> Option<P<ModifierList>> {
        if kinds.is_empty() {
            return None;
        }
        let mods: Vec<P<Node>> = kinds.iter().map(|&k| self.f.new_modifier(k)).collect();
        Some(self.f.new_modifier_list(mods))
    }

    fn modifiers_with_nodes(&self, mods: Vec<P<Node>>) -> Option<P<ModifierList>> {
        if mods.is_empty() {
            None
        } else {
            Some(self.f.new_modifier_list(mods))
        }
    }

    fn ident(&self, id: &ast::Identifier<Loc, Loc>) -> P<Node> {
        let n = self.f.new_identifier(alloc_str(id.name.as_str()));
        self.with_loc(n, &id.loc)
    }

    fn ident_str(&self, name: &str, loc: &Loc) -> P<Node> {
        let n = self.f.new_identifier(alloc_str(name));
        self.with_loc(n, loc)
    }

    fn private_ident(&self, pn: &ast::PrivateName<Loc>) -> P<Node> {
        let text = format!("#{}", pn.name.as_str());
        let n = self.f.new_private_identifier(alloc_str(&text));
        self.with_loc(n, &pn.loc)
    }

    fn string_lit(&self, loc: &Loc, lit: &ast::StringLiteral<Loc>) -> P<Node> {
        let mut flags = TokenFlags::None;
        if lit.raw.starts_with('\'') {
            flags |= TokenFlags::SingleQuote;
        }
        let n = self
            .f
            .new_string_literal(alloc_str(lit.value.as_str()), flags);
        self.with_loc(n, loc)
    }

    fn number_lit(&self, loc: &Loc, lit: &ast::NumberLiteral<Loc>) -> P<Node> {
        let raw = lit.raw.as_str();
        let mut flags = TokenFlags::None;
        if raw.contains('_') {
            flags |= TokenFlags::ContainsSeparator;
        }
        if raw.starts_with("0x") || raw.starts_with("0X") {
            flags |= TokenFlags::HexSpecifier;
        } else if raw.starts_with("0b") || raw.starts_with("0B") {
            flags |= TokenFlags::BinarySpecifier;
        } else if raw.starts_with("0o") || raw.starts_with("0O") {
            flags |= TokenFlags::OctalSpecifier;
        } else if raw.contains('e') || raw.contains('E') {
            flags |= TokenFlags::Scientific;
        }
        let normalized = if lit.value.is_finite() {
            tsrs_core::jsnum::format_ecma_finite(lit.value)
        } else {
            raw.replace('_', "")
        };
        let n = self.f.new_numeric_literal(alloc_str(&normalized), flags);
        self.with_loc(n, loc)
    }

    fn bigint_lit(&self, loc: &Loc, lit: &ast::BigIntLiteral<Loc>) -> P<Node> {
        let raw = lit.raw.replace('_', "");
        let normalized = if let Some(hex) = raw
            .strip_prefix("0x")
            .or_else(|| raw.strip_prefix("0X"))
            .and_then(|s| s.strip_suffix('n'))
        {
            u128::from_str_radix(hex, 16)
                .map(|v| format!("{v}n"))
                .unwrap_or(raw)
        } else if let Some(bin) = raw
            .strip_prefix("0b")
            .or_else(|| raw.strip_prefix("0B"))
            .and_then(|s| s.strip_suffix('n'))
        {
            u128::from_str_radix(bin, 2)
                .map(|v| format!("{v}n"))
                .unwrap_or(raw)
        } else if let Some(oct) = raw
            .strip_prefix("0o")
            .or_else(|| raw.strip_prefix("0O"))
            .and_then(|s| s.strip_suffix('n'))
        {
            u128::from_str_radix(oct, 8)
                .map(|v| format!("{v}n"))
                .unwrap_or(raw)
        } else {
            raw
        };
        let n = self
            .f
            .new_big_int_literal(alloc_str(&normalized), TokenFlags::None);
        self.with_loc(n, loc)
    }

    fn keyword_type(&self, kind: Kind, loc: &Loc) -> P<Node> {
        self.with_loc(self.f.new_keyword_type_node(kind), loc)
    }

    fn fix_consecutive_overloads(&self, nodes: &[P<Node>]) {
        for pair in nodes.windows(2) {
            let prev = pair[0];
            let next = pair[1];
            let is_overload_like = matches!(
                prev.kind(),
                Kind::FunctionDeclaration
                    | Kind::MethodDeclaration
                    | Kind::MethodSignature
                    | Kind::Constructor
            );
            if !is_overload_like {
                continue;
            }
            let (Some(prev_start), Some(mut prev_end)) =
                (prev.pos().source_offset(), prev.end().source_offset())
            else {
                continue;
            };
            let (Some(next_start), Some(next_end)) =
                (next.pos().source_offset(), next.end().source_offset())
            else {
                continue;
            };
            if prev_start > prev_end
                || prev_end > next_start
                || next_start as usize > self.source_text.len()
            {
                continue;
            }
            // Advance `prev_end` past a trailing semicolon (Flow's `DeclareMethod` loc ends at `)` before `;`).
            let gap = &self.source_text[prev_end as usize..next_start as usize];
            let trimmed = gap.trim_start_matches([' ', '\t']);
            if trimmed.starts_with(';') {
                let semi_offset = gap.len() - trimmed.len() + 1;
                prev_end += semi_offset as u32;
                prev.set_loc(TextRange::new(prev_start, prev_end));
            }
            // In `tsrs_ast`, consecutive overload declarations satisfy `prev.end() == next.pos()`,
            // where `next.pos()` includes leading whitespace/comments skipped by `tsrs_scanner::skip_trivia`.
            let rem_gap = &self.source_text[prev_end as usize..next_start as usize];
            if is_trivia_only(rem_gap) && prev_end <= next_end {
                next.set_loc(TextRange::new(prev_end, next_end));
            }
        }
    }

    fn convert_statement_list(&self, stmts: &[statement::Statement<Loc, Loc>]) -> Vec<P<Node>> {
        let out: Vec<P<Node>> = stmts.iter().map(|s| self.convert_statement(s)).collect();
        self.fix_consecutive_overloads(&out);
        out
    }

    fn convert_statement(&self, stmt: &statement::Statement<Loc, Loc>) -> P<Node> {
        self.convert_statement_with_extra_mods(stmt, &[])
    }

    fn convert_statement_with_extra_mods(
        &self,
        stmt: &statement::Statement<Loc, Loc>,
        extra_mods: &[Kind],
    ) -> P<Node> {
        use statement::StatementInner;
        match stmt.deref() {
            StatementInner::Block { loc, inner } => self.convert_block(loc, inner),
            StatementInner::Break { loc, inner } => {
                let label = inner.label.as_ref().map(|l| self.ident(l));
                self.with_loc(self.f.new_break_statement(label), loc)
            }
            StatementInner::Continue { loc, inner } => {
                let label = inner.label.as_ref().map(|l| self.ident(l));
                self.with_loc(self.f.new_continue_statement(label), loc)
            }
            StatementInner::Debugger { loc, .. } => {
                self.with_loc(self.f.new_debugger_statement(), loc)
            }
            StatementInner::Empty { loc, .. } => self.with_loc(self.f.new_empty_statement(), loc),
            StatementInner::Expression { loc, inner } => {
                let expr = self.convert_expr(&inner.expression);
                self.with_loc(self.f.new_expression_statement(expr), loc)
            }
            StatementInner::If { loc, inner } => {
                let cond = self.convert_expr(&inner.test);
                let then_s = self.convert_statement(&inner.consequent);
                let else_s = inner
                    .alternate
                    .as_ref()
                    .map(|alt| self.convert_statement(&alt.body));
                self.with_loc(self.f.new_if_statement(cond, then_s, else_s), loc)
            }
            StatementInner::Labeled { loc, inner } => {
                let label = self.ident(&inner.label);
                let body = self.convert_statement(&inner.body);
                self.with_loc(self.f.new_labeled_statement(label, body), loc)
            }
            StatementInner::Return { loc, inner } => {
                let arg = inner.argument.as_ref().map(|e| self.convert_expr(e));
                self.with_loc(self.f.new_return_statement(arg), loc)
            }
            StatementInner::Throw { loc, inner } => {
                let arg = self.convert_expr(&inner.argument);
                self.with_loc(self.f.new_throw_statement(arg), loc)
            }
            StatementInner::Switch { loc, inner } => {
                let disc = self.convert_expr(&inner.discriminant);
                let clauses: Vec<P<Node>> = inner
                    .cases
                    .iter()
                    .map(|c| {
                        let stmts = self.node_list(self.convert_statement_list(&c.consequent));
                        let node = match &c.test {
                            Some(test) => {
                                let te = self.convert_expr(test);
                                self.f.new_case_clause(te, stmts)
                            }
                            None => self.f.new_default_clause(stmts),
                        };
                        self.with_loc(node, &c.loc)
                    })
                    .collect();
                let block = self.f.new_case_block(self.node_list(clauses));
                self.with_loc(self.f.new_switch_statement(disc, block), loc)
            }
            StatementInner::Try { loc, inner } => {
                let try_block = self.convert_block(&inner.block.0, &inner.block.1);
                let catch_clause = inner.handler.as_ref().map(|h| {
                    let var_decl = h.param.as_ref().map(|p| {
                        let (name, ty, _) = self.convert_pattern_to_binding_and_type(p);
                        let vd = self.f.new_variable_declaration(name, None, ty, None);
                        self.with_loc(vd, p.loc())
                    });
                    let body = self.convert_block(&h.body.0, &h.body.1);
                    self.with_loc(self.f.new_catch_clause(var_decl, body), &h.loc)
                });
                let finally_block = inner
                    .finalizer
                    .as_ref()
                    .map(|(floc, fblk)| self.convert_block(floc, fblk));
                self.with_loc(
                    self.f
                        .new_try_statement(try_block, catch_clause, finally_block),
                    loc,
                )
            }
            StatementInner::While { loc, inner } => {
                let test = self.convert_expr(&inner.test);
                let body = self.convert_statement(&inner.body);
                self.with_loc(self.f.new_while_statement(test, body), loc)
            }
            StatementInner::DoWhile { loc, inner } => {
                let body = self.convert_statement(&inner.body);
                let test = self.convert_expr(&inner.test);
                self.with_loc(self.f.new_do_statement(body, test), loc)
            }
            StatementInner::With { loc, inner } => {
                let obj = self.convert_expr(&inner.object);
                let body = self.convert_statement(&inner.body);
                self.with_loc(self.f.new_with_statement(obj, body), loc)
            }
            StatementInner::For { loc, inner } => {
                let init = inner.init.as_ref().map(|i| match i {
                    statement::for_::Init::InitDeclaration((dloc, vd)) => {
                        self.convert_var_decl_list(dloc, vd)
                    }
                    statement::for_::Init::InitExpression(e) => self.convert_expr(e),
                });
                let cond = inner.test.as_ref().map(|e| self.convert_expr(e));
                let upd = inner.update.as_ref().map(|e| self.convert_expr(e));
                let body = self.convert_statement(&inner.body);
                self.with_loc(self.f.new_for_statement(init, cond, upd, body), loc)
            }
            StatementInner::ForIn { loc, inner } => {
                let left = match &inner.left {
                    statement::for_in::Left::LeftDeclaration((dloc, vd)) => {
                        self.convert_var_decl_list(dloc, vd)
                    }
                    statement::for_in::Left::LeftPattern(p) => self.convert_pattern_as_expr(p),
                };
                let right = self.convert_expr(&inner.right);
                let body = self.convert_statement(&inner.body);
                self.with_loc(
                    self.f.new_for_in_or_of_statement(
                        Kind::ForInStatement,
                        None,
                        left,
                        right,
                        body,
                    ),
                    loc,
                )
            }
            StatementInner::ForOf { loc, inner } => {
                let await_mod = inner.await_.then(|| self.f.new_token(Kind::AwaitKeyword));
                let left = match &inner.left {
                    statement::for_of::Left::LeftDeclaration((dloc, vd)) => {
                        self.convert_var_decl_list(dloc, vd)
                    }
                    statement::for_of::Left::LeftPattern(p) => self.convert_pattern_as_expr(p),
                };
                let right = self.convert_expr(&inner.right);
                let body = self.convert_statement(&inner.body);
                self.with_loc(
                    self.f.new_for_in_or_of_statement(
                        Kind::ForOfStatement,
                        await_mod,
                        left,
                        right,
                        body,
                    ),
                    loc,
                )
            }
            StatementInner::VariableDeclaration { loc, inner } => {
                let list = self.convert_var_decl_list(loc, inner);
                self.with_loc(
                    self.f
                        .new_variable_statement(self.modifiers(extra_mods), list),
                    loc,
                )
            }
            StatementInner::DeclareVariable { loc, inner } => {
                let mut mods = extra_mods.to_vec();
                if self.has_declare_keyword(loc) && !mods.contains(&Kind::DeclareKeyword) {
                    mods.push(Kind::DeclareKeyword);
                }
                let vd = statement::VariableDeclaration {
                    declarations: inner.declarations.clone(),
                    kind: inner.kind,
                    comments: None,
                };
                let list = self.convert_var_decl_list(loc, &vd);
                self.with_loc(
                    self.f.new_variable_statement(self.modifiers(&mods), list),
                    loc,
                )
            }
            StatementInner::FunctionDeclaration { loc, inner } => {
                self.convert_function_decl(loc, inner, extra_mods)
            }
            StatementInner::DeclareFunction { loc, inner } => {
                let mut mods = extra_mods.to_vec();
                if !inner.implicit_declare
                    && self.has_declare_keyword(loc)
                    && !mods.contains(&Kind::DeclareKeyword)
                {
                    mods.push(Kind::DeclareKeyword);
                }
                self.convert_declare_function(loc, inner, &mods)
            }
            StatementInner::ClassDeclaration { loc, inner } => {
                self.convert_class(loc, inner, false, extra_mods)
            }
            StatementInner::DeclareClass { loc, inner } => {
                let mut mods = extra_mods.to_vec();
                if self.has_declare_keyword(loc) && !mods.contains(&Kind::DeclareKeyword) {
                    mods.push(Kind::DeclareKeyword);
                }
                if self.source_has_keyword_prefix(loc, "abstract")
                    && !mods.contains(&Kind::AbstractKeyword)
                {
                    mods.push(Kind::AbstractKeyword);
                }
                self.convert_declare_class(loc, inner, &mods)
            }
            StatementInner::InterfaceDeclaration { loc, inner } => {
                self.convert_interface_decl(loc, inner, extra_mods)
            }
            StatementInner::DeclareInterface { loc, inner } => {
                let mut mods = extra_mods.to_vec();
                if self.has_declare_keyword(loc) && !mods.contains(&Kind::DeclareKeyword) {
                    mods.push(Kind::DeclareKeyword);
                }
                self.convert_interface_decl(loc, inner, &mods)
            }
            StatementInner::TypeAlias { loc, inner } => {
                let tparams = self.convert_type_params_opt(inner.tparams.as_ref());
                let ty = self.convert_type(&inner.right);
                self.with_loc(
                    self.f.new_type_alias_declaration(
                        self.modifiers(extra_mods),
                        self.ident(&inner.id),
                        tparams,
                        Some(ty),
                    ),
                    loc,
                )
            }
            StatementInner::DeclareTypeAlias { loc, inner } => {
                let mut mods = extra_mods.to_vec();
                if self.has_declare_keyword(loc) && !mods.contains(&Kind::DeclareKeyword) {
                    mods.push(Kind::DeclareKeyword);
                }
                let tparams = self.convert_type_params_opt(inner.tparams.as_ref());
                let ty = self.convert_type(&inner.right);
                self.with_loc(
                    self.f.new_type_alias_declaration(
                        self.modifiers(&mods),
                        self.ident(&inner.id),
                        tparams,
                        Some(ty),
                    ),
                    loc,
                )
            }
            StatementInner::OpaqueType { loc, inner }
            | StatementInner::DeclareOpaqueType { loc, inner } => {
                let tparams = self.convert_type_params_opt(inner.tparams.as_ref());
                let ty = inner
                    .impl_type
                    .as_ref()
                    .or(inner.upper_bound.as_ref())
                    .map(|t| self.convert_type(t))
                    .unwrap_or_else(|| self.keyword_type(Kind::UnknownKeyword, loc));
                self.with_loc(
                    self.f.new_type_alias_declaration(
                        self.modifiers(extra_mods),
                        self.ident(&inner.id),
                        tparams,
                        Some(ty),
                    ),
                    loc,
                )
            }
            StatementInner::EnumDeclaration { loc, inner } => {
                self.convert_enum_decl(loc, inner, extra_mods)
            }
            StatementInner::DeclareEnum { loc, inner } => {
                let mut mods = extra_mods.to_vec();
                if self.has_declare_keyword(loc) && !mods.contains(&Kind::DeclareKeyword) {
                    mods.push(Kind::DeclareKeyword);
                }
                self.convert_enum_decl(loc, inner, &mods)
            }
            StatementInner::DeclareNamespace { loc, inner } => {
                self.convert_declare_namespace(loc, inner, extra_mods)
            }
            StatementInner::DeclareModule { loc, inner } => {
                let mut mods = extra_mods.to_vec();
                if self.has_declare_keyword(loc) && !mods.contains(&Kind::DeclareKeyword) {
                    mods.push(Kind::DeclareKeyword);
                }
                let name = match &inner.id {
                    statement::declare_module::Id::Identifier(id) => self.ident(id),
                    statement::declare_module::Id::Literal((sloc, lit)) => {
                        self.string_lit(sloc, lit)
                    }
                };
                let is_shorthand = inner.body.1.body.is_empty() && {
                    let bstart =
                        self.range(&inner.body.0).pos().source_offset().unwrap_or(0) as usize;
                    !self
                        .source_text
                        .get(bstart..)
                        .is_some_and(|s| s.trim_start().starts_with('{'))
                };
                let body_opt = if is_shorthand {
                    None
                } else {
                    let body_stmts = self.convert_statement_list(&inner.body.1.body);
                    Some(self.with_loc(
                        self.f.new_module_block(self.node_list(body_stmts)),
                        &inner.body.0,
                    ))
                };
                self.with_loc(
                    self.f.new_module_declaration(
                        self.modifiers(&mods),
                        Kind::ModuleKeyword,
                        name,
                        None,
                        body_opt,
                    ),
                    loc,
                )
            }
            StatementInner::DeclareModuleExports { loc, inner } => {
                // Flow `declare module.exports: T` -> ambient `export =` via synthetic expression
                let ty = self.convert_type(&inner.annot.annotation);
                let expr = self
                    .f
                    .new_as_expression(self.f.new_keyword_expression(Kind::UndefinedKeyword), ty);
                self.with_loc(self.f.new_export_assignment(None, true, None, expr), loc)
            }
            StatementInner::ImportDeclaration { loc, inner } => {
                self.convert_import_decl(loc, inner)
            }
            StatementInner::ImportEqualsDeclaration { loc, inner } => {
                let mut mods = extra_mods.to_vec();
                if inner.is_export && !mods.contains(&Kind::ExportKeyword) {
                    mods.push(Kind::ExportKeyword);
                }
                let is_type_only = inner.import_kind == statement::ImportKind::ImportType;
                let mref = match &inner.module_reference {
                    statement::import_equals_declaration::ModuleReference::ExternalModuleReference(
                        sloc,
                        lit,
                    ) => {
                        let s = self.string_lit(sloc, lit);
                        self.with_loc(self.f.new_external_module_reference(s), sloc)
                    }
                    statement::import_equals_declaration::ModuleReference::Identifier(gid) => {
                        self.convert_generic_ident_to_entity_name(gid)
                    }
                };
                self.with_loc(
                    self.f.new_import_equals_declaration(
                        self.modifiers(&mods),
                        is_type_only,
                        self.ident(&inner.id),
                        mref,
                    ),
                    loc,
                )
            }
            StatementInner::ExportNamedDeclaration { loc, inner } => {
                self.convert_export_named_decl(loc, inner)
            }
            StatementInner::ExportDefaultDeclaration { loc, inner } => {
                self.convert_export_default_decl(loc, inner)
            }
            StatementInner::DeclareExportDeclaration { loc, inner } => {
                self.convert_declare_export_decl(loc, inner)
            }
            StatementInner::ExportAssignment { loc, inner } => {
                let expr = match &inner.rhs {
                    statement::ExportAssignmentRhs::Expression(e) => self.convert_expr(e),
                    statement::ExportAssignmentRhs::DeclareFunction(floc, df) => df
                        .id
                        .as_ref()
                        .map(|id| self.ident(id))
                        .unwrap_or_else(|| self.ident_str("default", floc)),
                };
                self.with_loc(self.f.new_export_assignment(None, true, None, expr), loc)
            }
            StatementInner::NamespaceExportDeclaration { loc, inner } => self.with_loc(
                self.f
                    .new_namespace_export_declaration(None, self.ident(&inner.id)),
                loc,
            ),
            StatementInner::ComponentDeclaration { loc, inner } => {
                // Lower Flow component declaration to function declaration for TS checking.
                let mut mods = extra_mods.to_vec();
                if inner.async_ {
                    mods.push(Kind::AsyncKeyword);
                }
                let tparams = self.convert_type_params_opt(inner.tparams.as_ref());
                let body = inner
                    .body
                    .as_ref()
                    .map(|(bloc, blk)| self.convert_block(bloc, blk));
                self.with_loc(
                    self.f.new_function_declaration(
                        self.modifiers(&mods),
                        None,
                        Some(self.ident(&inner.id)),
                        tparams,
                        Some(self.node_list(Vec::new())),
                        None,
                        None,
                        body,
                    ),
                    loc,
                )
            }
            StatementInner::DeclareComponent { loc, inner } => {
                let mut mods = extra_mods.to_vec();
                if !mods.contains(&Kind::DeclareKeyword) {
                    mods.push(Kind::DeclareKeyword);
                }
                let tparams = self.convert_type_params_opt(inner.tparams.as_ref());
                self.with_loc(
                    self.f.new_function_declaration(
                        self.modifiers(&mods),
                        None,
                        Some(self.ident(&inner.id)),
                        tparams,
                        Some(self.node_list(Vec::new())),
                        Some(self.keyword_type(Kind::AnyKeyword, loc)),
                        None,
                        None,
                    ),
                    loc,
                )
            }
            StatementInner::RecordDeclaration { loc, inner } => {
                let tparams = self.convert_type_params_opt(inner.tparams.as_ref());
                self.with_loc(
                    self.f.new_class_declaration(
                        self.modifiers(extra_mods),
                        Some(self.ident(&inner.id)),
                        tparams,
                        None,
                        self.node_list(Vec::new()),
                    ),
                    loc,
                )
            }
            StatementInner::Match { loc, .. } => self.with_loc(self.f.new_empty_statement(), loc),
        }
    }

    fn convert_block(&self, loc: &Loc, block: &statement::Block<Loc, Loc>) -> P<Node> {
        let stmts = self.convert_statement_list(&block.body);
        self.with_loc(self.f.new_block(self.node_list(stmts), true), loc)
    }

    fn convert_var_decl_list(
        &self,
        loc: &Loc,
        vd: &statement::VariableDeclaration<Loc, Loc>,
    ) -> P<Node> {
        let flags = match vd.kind {
            VariableKind::Var => NodeFlags::None,
            VariableKind::Let => NodeFlags::Let,
            VariableKind::Const => {
                let start = self.range(loc).pos().source_offset().unwrap_or(0) as usize;
                let s = self
                    .source_text
                    .get(start..)
                    .map(str::trim_start)
                    .unwrap_or("");
                if s.starts_with("await")
                    && s[5..].trim_start().strip_prefix("using").is_some_and(|r| {
                        r.starts_with(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$')
                    })
                {
                    NodeFlags::AwaitUsing
                } else if s.strip_prefix("using").is_some_and(|r| {
                    r.starts_with(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$')
                }) {
                    NodeFlags::Using
                } else {
                    NodeFlags::Const
                }
            }
        };
        let decls: Vec<P<Node>> = vd
            .declarations
            .iter()
            .map(|d| {
                let (name, ty, _) = self.convert_pattern_to_binding_and_type(&d.id);
                let excl = d.definite.then(|| self.f.new_token(Kind::ExclamationToken));
                let init = d.init.as_ref().map(|e| self.convert_expr(e));
                let node = self.f.new_variable_declaration(name, excl, ty, init);
                self.with_loc(node, &d.loc)
            })
            .collect();
        self.with_loc(
            self.f
                .new_variable_declaration_list(self.node_list(decls), flags),
            loc,
        )
    }

    fn convert_function_decl(
        &self,
        loc: &Loc,
        func: &function::Function<Loc, Loc>,
        extra_mods: &[Kind],
    ) -> P<Node> {
        let mut mods = extra_mods.to_vec();
        if func.async_ && !mods.contains(&Kind::AsyncKeyword) {
            mods.push(Kind::AsyncKeyword);
        }
        let asterisk = func
            .generator
            .then(|| self.f.new_token(Kind::AsteriskToken));
        let name = func.id.as_ref().map(|id| self.ident(id));
        let tparams = self.convert_type_params_opt(func.tparams.as_ref());
        let params = self.convert_function_params(&func.params);
        let ret = self.convert_function_return(&func.return_);
        let body = match &func.body {
            function::Body::BodyBlock((bloc, blk)) => Some(self.convert_block(bloc, blk)),
            function::Body::BodyExpression(e) => {
                let expr = self.convert_expr(e);
                let ret_stmt = self.f.new_return_statement(Some(expr));
                Some(self.f.new_block(self.node_list(vec![ret_stmt]), false))
            }
        };
        self.with_loc(
            self.f.new_function_declaration(
                self.modifiers(&mods),
                asterisk,
                name,
                tparams,
                Some(params),
                ret,
                None,
                body,
            ),
            loc,
        )
    }

    fn convert_declare_function(
        &self,
        loc: &Loc,
        df: &statement::DeclareFunction<Loc, Loc>,
        mods: &[Kind],
    ) -> P<Node> {
        let name = df.id.as_ref().map(|id| self.ident(id));
        if let types::TypeInner::Function { inner, .. } = df.annot.annotation.deref() {
            let tparams = self.convert_type_params_opt(inner.tparams.as_ref());
            let params = self.convert_type_function_params(&inner.params);
            let ret = self.convert_type_function_return(&inner.return_);
            return self.with_loc(
                self.f.new_function_declaration(
                    self.modifiers(mods),
                    None,
                    name,
                    tparams,
                    Some(params),
                    ret,
                    None,
                    None,
                ),
                loc,
            );
        }
        let ret = Some(self.convert_type(&df.annot.annotation));
        self.with_loc(
            self.f.new_function_declaration(
                self.modifiers(mods),
                None,
                name,
                None,
                Some(self.node_list(Vec::new())),
                ret,
                None,
                None,
            ),
            loc,
        )
    }

    fn convert_class(
        &self,
        loc: &Loc,
        cls: &class::Class<Loc, Loc>,
        is_expr: bool,
        extra_mods: &[Kind],
    ) -> P<Node> {
        let mut mod_nodes: Vec<P<Node>> = cls
            .class_decorators
            .iter()
            .map(|d| {
                let expr = self.convert_expr(&d.expression);
                self.with_loc(self.f.new_decorator(expr), &d.loc)
            })
            .collect();
        for &k in extra_mods {
            mod_nodes.push(self.f.new_modifier(k));
        }
        if cls.abstract_ && !extra_mods.contains(&Kind::AbstractKeyword) {
            mod_nodes.push(self.f.new_modifier(Kind::AbstractKeyword));
        }
        let name = cls.id.as_ref().map(|id| self.ident(id));
        let tparams = self.convert_type_params_opt(cls.tparams.as_ref());
        let mut clauses = Vec::new();
        if let Some(ext) = &cls.extends {
            let expr = self.convert_expr(&ext.expr);
            let targs = self.convert_type_args_opt(ext.targs.as_ref());
            let ewt = self.with_loc(
                self.f.new_expression_with_type_arguments(expr, targs),
                &ext.loc,
            );
            clauses.push(
                self.with_loc(
                    self.f
                        .new_heritage_clause(Kind::ExtendsKeyword, self.node_list(vec![ewt])),
                    &ext.loc,
                ),
            );
        }
        if let Some(imp) = &cls.implements {
            let ifaces: Vec<P<Node>> = imp
                .interfaces
                .iter()
                .map(|i| {
                    let expr = self.convert_generic_ident_to_expr(&i.id);
                    let targs = self.convert_type_args_opt(i.targs.as_ref());
                    self.with_loc(
                        self.f.new_expression_with_type_arguments(expr, targs),
                        &i.loc,
                    )
                })
                .collect();
            if !ifaces.is_empty() {
                clauses.push(
                    self.with_loc(
                        self.f
                            .new_heritage_clause(Kind::ImplementsKeyword, self.node_list(ifaces)),
                        &imp.loc,
                    ),
                );
            }
        }
        let members: Vec<P<Node>> = cls
            .body
            .body
            .iter()
            .map(|el| self.convert_class_body_element(el))
            .collect();
        self.fix_consecutive_overloads(&members);
        let node = if is_expr {
            self.f.new_class_expression(
                self.modifiers_with_nodes(mod_nodes),
                name,
                tparams,
                self.opt_node_list(clauses),
                self.node_list(members),
            )
        } else {
            self.f.new_class_declaration(
                self.modifiers_with_nodes(mod_nodes),
                name,
                tparams,
                self.opt_node_list(clauses),
                self.node_list(members),
            )
        };
        self.with_loc(node, loc)
    }

    fn convert_class_body_element(&self, elem: &class::BodyElement<Loc, Loc>) -> P<Node> {
        match elem {
            class::BodyElement::Method(m) => {
                let mut mod_nodes: Vec<P<Node>> = m
                    .decorators
                    .iter()
                    .map(|d| {
                        self.with_loc(
                            self.f.new_decorator(self.convert_expr(&d.expression)),
                            &d.loc,
                        )
                    })
                    .collect();
                self.push_ts_accessibility_mod(&m.ts_accessibility, &mut mod_nodes);
                if m.static_ {
                    mod_nodes.push(self.f.new_modifier(Kind::StaticKeyword));
                }
                if m.override_ {
                    mod_nodes.push(self.f.new_modifier(Kind::OverrideKeyword));
                }
                let func = &m.value.1;
                if func.async_ {
                    mod_nodes.push(self.f.new_modifier(Kind::AsyncKeyword));
                }
                let asterisk = func
                    .generator
                    .then(|| self.f.new_token(Kind::AsteriskToken));
                let tparams = self.convert_type_params_opt(func.tparams.as_ref());
                let params = self.convert_function_params(&func.params);
                let ret = self.convert_function_return(&func.return_);
                let body = match &func.body {
                    function::Body::BodyBlock((bloc, blk)) => Some(self.convert_block(bloc, blk)),
                    function::Body::BodyExpression(e) => {
                        let ret_s = self.f.new_return_statement(Some(self.convert_expr(e)));
                        Some(self.f.new_block(self.node_list(vec![ret_s]), false))
                    }
                };
                let mods = self.modifiers_with_nodes(mod_nodes);
                let node = match m.kind {
                    class::MethodKind::Constructor => self.f.new_constructor_declaration(
                        mods,
                        tparams,
                        Some(params),
                        ret,
                        None,
                        body,
                    ),
                    class::MethodKind::Get => {
                        let name = self.convert_object_key(&m.key);
                        self.f.new_get_accessor_declaration(
                            mods,
                            name,
                            tparams,
                            Some(params),
                            ret,
                            None,
                            body,
                        )
                    }
                    class::MethodKind::Set => {
                        let name = self.convert_object_key(&m.key);
                        self.f.new_set_accessor_declaration(
                            mods,
                            name,
                            tparams,
                            Some(params),
                            ret,
                            None,
                            body,
                        )
                    }
                    class::MethodKind::Method => {
                        let name = self.convert_object_key(&m.key);
                        self.f.new_method_declaration(
                            mods,
                            asterisk,
                            name,
                            None,
                            tparams,
                            Some(params),
                            ret,
                            None,
                            body,
                        )
                    }
                };
                self.with_loc(node, &m.loc)
            }
            class::BodyElement::Property(p) => {
                let mut mod_nodes: Vec<P<Node>> = p
                    .decorators
                    .iter()
                    .map(|d| {
                        self.with_loc(
                            self.f.new_decorator(self.convert_expr(&d.expression)),
                            &d.loc,
                        )
                    })
                    .collect();
                if matches!(p.value, class::property::Value::Declared) {
                    mod_nodes.push(self.f.new_modifier(Kind::DeclareKeyword));
                }
                self.push_ts_accessibility_mod(&p.ts_accessibility, &mut mod_nodes);
                if p.static_ {
                    mod_nodes.push(self.f.new_modifier(Kind::StaticKeyword));
                }
                if p.override_ {
                    mod_nodes.push(self.f.new_modifier(Kind::OverrideKeyword));
                }
                if p.variance.as_ref().is_some_and(|v| {
                    v.kind == VarianceKind::Readonly || v.kind == VarianceKind::Plus
                }) {
                    mod_nodes.push(self.f.new_modifier(Kind::ReadonlyKeyword));
                }
                let key_loc = match &p.key {
                    expression::object::Key::Identifier(id) => &id.loc,
                    expression::object::Key::StringLiteral((l, _))
                    | expression::object::Key::NumberLiteral((l, _))
                    | expression::object::Key::BigIntLiteral((l, _)) => l,
                    expression::object::Key::Computed(ck) => &ck.loc,
                    expression::object::Key::PrivateName(pn) => &pn.loc,
                };
                if self.has_accessor_modifier(&p.loc, key_loc) {
                    mod_nodes.push(self.f.new_modifier(Kind::AccessorKeyword));
                }
                let name = self.convert_object_key(&p.key);
                let postfix = if p.optional {
                    Some(self.f.new_token(Kind::QuestionToken))
                } else if p.definite {
                    Some(self.f.new_token(Kind::ExclamationToken))
                } else {
                    None
                };
                let ty = self.convert_annot_or_hint(&p.annot);
                let init = match &p.value {
                    class::property::Value::Initialized(e) => Some(self.convert_expr(e)),
                    class::property::Value::Declared | class::property::Value::Uninitialized => {
                        None
                    }
                };
                self.with_loc(
                    self.f.new_property_declaration(
                        self.modifiers_with_nodes(mod_nodes),
                        name,
                        postfix,
                        ty,
                        init,
                    ),
                    &p.loc,
                )
            }
            class::BodyElement::PrivateField(pf) => {
                let mut mod_nodes: Vec<P<Node>> = pf
                    .decorators
                    .iter()
                    .map(|d| {
                        self.with_loc(
                            self.f.new_decorator(self.convert_expr(&d.expression)),
                            &d.loc,
                        )
                    })
                    .collect();
                if pf.static_ {
                    mod_nodes.push(self.f.new_modifier(Kind::StaticKeyword));
                }
                if pf.override_ {
                    mod_nodes.push(self.f.new_modifier(Kind::OverrideKeyword));
                }
                if pf.variance.as_ref().is_some_and(|v| {
                    v.kind == VarianceKind::Readonly || v.kind == VarianceKind::Plus
                }) {
                    mod_nodes.push(self.f.new_modifier(Kind::ReadonlyKeyword));
                }
                if self.has_accessor_modifier(&pf.loc, &pf.key.loc) {
                    mod_nodes.push(self.f.new_modifier(Kind::AccessorKeyword));
                }
                let name = self.private_ident(&pf.key);
                let postfix = if pf.optional {
                    Some(self.f.new_token(Kind::QuestionToken))
                } else if pf.definite {
                    Some(self.f.new_token(Kind::ExclamationToken))
                } else {
                    None
                };
                let ty = self.convert_annot_or_hint(&pf.annot);
                let init = match &pf.value {
                    class::property::Value::Initialized(e) => Some(self.convert_expr(e)),
                    class::property::Value::Declared | class::property::Value::Uninitialized => {
                        None
                    }
                };
                self.with_loc(
                    self.f.new_property_declaration(
                        self.modifiers_with_nodes(mod_nodes),
                        name,
                        postfix,
                        ty,
                        init,
                    ),
                    &pf.loc,
                )
            }
            class::BodyElement::StaticBlock(sb) => {
                let stmts = self.convert_statement_list(&sb.body);
                let blk = self.with_loc(self.f.new_block(self.node_list(stmts), true), &sb.loc);
                self.with_loc(
                    self.f.new_class_static_block_declaration(None, blk),
                    &sb.loc,
                )
            }
            class::BodyElement::DeclareMethod(dm) => {
                let mut mod_nodes = Vec::new();
                self.push_ts_accessibility_mod(&dm.ts_accessibility, &mut mod_nodes);
                if dm.static_ {
                    mod_nodes.push(self.f.new_modifier(Kind::StaticKeyword));
                }
                if dm.override_ {
                    mod_nodes.push(self.f.new_modifier(Kind::OverrideKeyword));
                }
                let mods = self.modifiers_with_nodes(mod_nodes);
                let (tparams, params, ret) = match dm.annot.annotation.deref() {
                    types::TypeInner::Function { inner, .. } => (
                        self.convert_type_params_opt(inner.tparams.as_ref()),
                        self.convert_type_function_params(&inner.params),
                        self.convert_type_function_return(&inner.return_),
                    ),
                    _ => (
                        None,
                        self.node_list(Vec::new()),
                        Some(self.convert_type(&dm.annot.annotation)),
                    ),
                };
                let node = match dm.kind {
                    class::MethodKind::Constructor => self.f.new_constructor_declaration(
                        mods,
                        tparams,
                        Some(params),
                        ret,
                        None,
                        None,
                    ),
                    class::MethodKind::Get => self.f.new_get_accessor_declaration(
                        mods,
                        self.convert_object_key(&dm.key),
                        tparams,
                        Some(params),
                        ret,
                        None,
                        None,
                    ),
                    class::MethodKind::Set => self.f.new_set_accessor_declaration(
                        mods,
                        self.convert_object_key(&dm.key),
                        tparams,
                        Some(params),
                        ret,
                        None,
                        None,
                    ),
                    class::MethodKind::Method => {
                        let q = dm.optional.then(|| self.f.new_token(Kind::QuestionToken));
                        self.f.new_method_declaration(
                            mods,
                            None,
                            self.convert_object_key(&dm.key),
                            q,
                            tparams,
                            Some(params),
                            ret,
                            None,
                            None,
                        )
                    }
                };
                self.with_loc(node, &dm.loc)
            }
            class::BodyElement::AbstractMethod(am) => {
                let mut mod_nodes = Vec::new();
                self.push_ts_accessibility_mod(&am.ts_accessibility, &mut mod_nodes);
                mod_nodes.push(self.f.new_modifier(Kind::AbstractKeyword));
                if am.override_ {
                    mod_nodes.push(self.f.new_modifier(Kind::OverrideKeyword));
                }
                let fn_ty = &am.annot.1;
                let tparams = self.convert_type_params_opt(fn_ty.tparams.as_ref());
                let params = self.convert_type_function_params(&fn_ty.params);
                let ret = self.convert_type_function_return(&fn_ty.return_);
                self.with_loc(
                    self.f.new_method_declaration(
                        self.modifiers_with_nodes(mod_nodes),
                        None,
                        self.convert_object_key(&am.key),
                        None,
                        tparams,
                        Some(params),
                        ret,
                        None,
                        None,
                    ),
                    &am.loc,
                )
            }
            class::BodyElement::AbstractProperty(ap) => {
                let mut mod_nodes = Vec::new();
                self.push_ts_accessibility_mod(&ap.ts_accessibility, &mut mod_nodes);
                mod_nodes.push(self.f.new_modifier(Kind::AbstractKeyword));
                if ap.override_ {
                    mod_nodes.push(self.f.new_modifier(Kind::OverrideKeyword));
                }
                if ap.variance.as_ref().is_some_and(|v| {
                    v.kind == VarianceKind::Readonly || v.kind == VarianceKind::Plus
                }) {
                    mod_nodes.push(self.f.new_modifier(Kind::ReadonlyKeyword));
                }
                let ty = self.convert_annot_or_hint(&ap.annot);
                self.with_loc(
                    self.f.new_property_declaration(
                        self.modifiers_with_nodes(mod_nodes),
                        self.convert_object_key(&ap.key),
                        None,
                        ty,
                        None,
                    ),
                    &ap.loc,
                )
            }
            class::BodyElement::IndexSignature(idx) => self.convert_type_indexer(idx),
        }
    }

    fn convert_declare_class(
        &self,
        loc: &Loc,
        dc: &statement::DeclareClass<Loc, Loc>,
        mods: &[Kind],
    ) -> P<Node> {
        let mut all_mods = mods.to_vec();
        if dc.abstract_ && !all_mods.contains(&Kind::AbstractKeyword) {
            all_mods.push(Kind::AbstractKeyword);
        }
        let tparams = self.convert_type_params_opt(dc.tparams.as_ref());
        let mut clauses = Vec::new();
        if let Some((eloc, ext)) = &dc.extends {
            let ewt = self.convert_declare_class_extends(eloc, ext);
            clauses.push(
                self.with_loc(
                    self.f
                        .new_heritage_clause(Kind::ExtendsKeyword, self.node_list(vec![ewt])),
                    eloc,
                ),
            );
        }
        if let Some(imp) = &dc.implements {
            let ifaces: Vec<P<Node>> = imp
                .interfaces
                .iter()
                .map(|i| {
                    let expr = self.convert_generic_ident_to_expr(&i.id);
                    let targs = self.convert_type_args_opt(i.targs.as_ref());
                    self.with_loc(
                        self.f.new_expression_with_type_arguments(expr, targs),
                        &i.loc,
                    )
                })
                .collect();
            if !ifaces.is_empty() {
                clauses.push(
                    self.with_loc(
                        self.f
                            .new_heritage_clause(Kind::ImplementsKeyword, self.node_list(ifaces)),
                        &imp.loc,
                    ),
                );
            }
        }
        let members = self.convert_declare_class_members(&dc.body.1);
        self.with_loc(
            self.f.new_class_declaration(
                self.modifiers(&all_mods),
                Some(self.ident(&dc.id)),
                tparams,
                self.opt_node_list(clauses),
                members,
            ),
            loc,
        )
    }

    fn convert_declare_class_extends(
        &self,
        loc: &Loc,
        ext: &statement::DeclareClassExtends<Loc, Loc>,
    ) -> P<Node> {
        match ext {
            statement::DeclareClassExtends::ExtendsIdent(g) => {
                let expr = self.convert_generic_ident_to_expr(&g.id);
                let targs = self.convert_type_args_opt(g.targs.as_ref());
                self.with_loc(self.f.new_expression_with_type_arguments(expr, targs), loc)
            }
            statement::DeclareClassExtends::ExtendsCall { callee, arg } => {
                let callee_expr = self.convert_generic_ident_to_expr(&callee.1.id);
                let arg_ewt = self.convert_declare_class_extends(&arg.0, &arg.1);
                let call = self.f.new_call_expression(
                    callee_expr,
                    None,
                    self.convert_type_args_opt(callee.1.targs.as_ref()),
                    self.node_list(vec![arg_ewt.as_expression_with_type_arguments().expression]),
                    NodeFlags::None,
                );
                self.with_loc(self.f.new_expression_with_type_arguments(call, None), loc)
            }
        }
    }

    fn convert_declare_class_members(&self, obj: &types::Object<Loc, Loc>) -> P<NodeList> {
        let mut members = Vec::new();
        for prop in obj.properties.iter() {
            match prop {
                types::object::Property::NormalProperty(np) => {
                    let mut mod_nodes = Vec::new();
                    self.push_ts_accessibility_mod(&np.ts_accessibility, &mut mod_nodes);
                    if np.static_ {
                        mod_nodes.push(self.f.new_modifier(Kind::StaticKeyword));
                    }
                    if np.abstract_ {
                        mod_nodes.push(self.f.new_modifier(Kind::AbstractKeyword));
                    }
                    if np.override_ {
                        mod_nodes.push(self.f.new_modifier(Kind::OverrideKeyword));
                    }
                    if np.variance.as_ref().is_some_and(|v| {
                        v.kind == VarianceKind::Readonly || v.kind == VarianceKind::Plus
                    }) {
                        mod_nodes.push(self.f.new_modifier(Kind::ReadonlyKeyword));
                    }
                    let mods = self.modifiers_with_nodes(mod_nodes);
                    let is_ctor = !np.static_
                        && matches!(&np.key, expression::object::Key::Identifier(id) if id.name.as_str() == "constructor");
                    match &np.value {
                        types::object::PropertyValue::Init(ty_opt) => {
                            if np.method {
                                if let Some(ty) = ty_opt {
                                    if let types::TypeInner::Function { inner, .. } = ty.deref() {
                                        let tparams =
                                            self.convert_type_params_opt(inner.tparams.as_ref());
                                        let params =
                                            self.convert_type_function_params(&inner.params);
                                        let ret = self.convert_type_function_return(&inner.return_);
                                        let node = if is_ctor {
                                            self.f.new_constructor_declaration(
                                                mods,
                                                tparams,
                                                Some(params),
                                                ret,
                                                None,
                                                None,
                                            )
                                        } else {
                                            let q = np
                                                .optional
                                                .then(|| self.f.new_token(Kind::QuestionToken));
                                            self.f.new_method_declaration(
                                                mods,
                                                None,
                                                self.convert_object_key(&np.key),
                                                q,
                                                tparams,
                                                Some(params),
                                                ret,
                                                None,
                                                None,
                                            )
                                        };
                                        members.push(self.with_loc(node, &np.loc));
                                        continue;
                                    }
                                }
                            }
                            let q = np.optional.then(|| self.f.new_token(Kind::QuestionToken));
                            let ty = ty_opt.as_ref().map(|t| self.convert_type(t));
                            let init = np.init.as_ref().map(|e| self.convert_expr(e));
                            members.push(self.with_loc(
                                self.f.new_property_declaration(
                                    mods,
                                    self.convert_object_key(&np.key),
                                    q,
                                    ty,
                                    init,
                                ),
                                &np.loc,
                            ));
                        }
                        types::object::PropertyValue::Get(_, fn_ty) => {
                            let tparams = self.convert_type_params_opt(fn_ty.tparams.as_ref());
                            let params = self.convert_type_function_params(&fn_ty.params);
                            let ret = self.convert_type_function_return(&fn_ty.return_);
                            members.push(self.with_loc(
                                self.f.new_get_accessor_declaration(
                                    mods,
                                    self.convert_object_key(&np.key),
                                    tparams,
                                    Some(params),
                                    ret,
                                    None,
                                    None,
                                ),
                                &np.loc,
                            ));
                        }
                        types::object::PropertyValue::Set(_, fn_ty) => {
                            let tparams = self.convert_type_params_opt(fn_ty.tparams.as_ref());
                            let params = self.convert_type_function_params(&fn_ty.params);
                            let ret = self.convert_type_function_return(&fn_ty.return_);
                            members.push(self.with_loc(
                                self.f.new_set_accessor_declaration(
                                    mods,
                                    self.convert_object_key(&np.key),
                                    tparams,
                                    Some(params),
                                    ret,
                                    None,
                                    None,
                                ),
                                &np.loc,
                            ));
                        }
                    }
                }
                types::object::Property::Indexer(idx) => {
                    members.push(self.convert_type_indexer(idx));
                }
                types::object::Property::PrivateField(pf) => {
                    members.push(self.with_loc(
                        self.f.new_property_declaration(
                            None,
                            self.private_ident(&pf.key),
                            None,
                            None,
                            None,
                        ),
                        &pf.loc,
                    ));
                }
                types::object::Property::CallProperty(_)
                | types::object::Property::SpreadProperty(_)
                | types::object::Property::InternalSlot(_)
                | types::object::Property::MappedType(_) => {}
            }
        }
        self.node_list(members)
    }

    fn convert_interface_decl(
        &self,
        loc: &Loc,
        iface: &statement::Interface<Loc, Loc>,
        mods: &[Kind],
    ) -> P<Node> {
        let tparams = self.convert_type_params_opt(iface.tparams.as_ref());
        let ext_exprs: Vec<P<Node>> = iface
            .extends
            .iter()
            .map(|(eloc, g)| {
                let expr = self.convert_generic_ident_to_expr(&g.id);
                let targs = self.convert_type_args_opt(g.targs.as_ref());
                self.with_loc(self.f.new_expression_with_type_arguments(expr, targs), eloc)
            })
            .collect();
        let heritage = if ext_exprs.is_empty() {
            None
        } else {
            Some(self.node_list(vec![self.f.new_heritage_clause(
                Kind::ExtendsKeyword,
                self.node_list(ext_exprs),
            )]))
        };
        let members = self.convert_type_object_members(&iface.body.1);
        self.with_loc(
            self.f.new_interface_declaration(
                self.modifiers(mods),
                self.ident(&iface.id),
                tparams,
                heritage,
                members,
            ),
            loc,
        )
    }

    fn convert_enum_decl(
        &self,
        loc: &Loc,
        en: &statement::EnumDeclaration<Loc, Loc>,
        extra_mods: &[Kind],
    ) -> P<Node> {
        let mut mods = extra_mods.to_vec();
        if en.const_ && !mods.contains(&Kind::ConstKeyword) {
            mods.push(Kind::ConstKeyword);
        }
        let members: Vec<P<Node>> = en
            .body
            .members
            .iter()
            .map(|m| match m {
                statement::enum_declaration::Member::DefaultedMember(dm) => {
                    let name = self.convert_enum_member_name(&dm.id);
                    self.with_loc(self.f.new_enum_member(name, None), &dm.loc)
                }
                statement::enum_declaration::Member::NumberMember(im) => {
                    let name = self.convert_enum_member_name(&im.id);
                    let init = self.number_lit(&im.init.0, &im.init.1);
                    self.with_loc(self.f.new_enum_member(name, Some(init)), &im.loc)
                }
                statement::enum_declaration::Member::StringMember(im) => {
                    let name = self.convert_enum_member_name(&im.id);
                    let init = self.string_lit(&im.init.0, &im.init.1);
                    self.with_loc(self.f.new_enum_member(name, Some(init)), &im.loc)
                }
                statement::enum_declaration::Member::BooleanMember(im) => {
                    let name = self.convert_enum_member_name(&im.id);
                    let init = self.with_loc(
                        self.f.new_token(if im.init.1.value {
                            Kind::TrueKeyword
                        } else {
                            Kind::FalseKeyword
                        }),
                        &im.init.0,
                    );
                    self.with_loc(self.f.new_enum_member(name, Some(init)), &im.loc)
                }
                statement::enum_declaration::Member::BigIntMember(im) => {
                    let name = self.convert_enum_member_name(&im.id);
                    let init = self.bigint_lit(&im.init.0, &im.init.1);
                    self.with_loc(self.f.new_enum_member(name, Some(init)), &im.loc)
                }
            })
            .collect();
        self.with_loc(
            self.f.new_enum_declaration(
                self.modifiers(&mods),
                self.ident(&en.id),
                self.node_list(members),
            ),
            loc,
        )
    }

    fn convert_enum_member_name(
        &self,
        name: &statement::enum_declaration::MemberName<Loc>,
    ) -> P<Node> {
        match name {
            statement::enum_declaration::MemberName::Identifier(id) => self.ident(id),
            statement::enum_declaration::MemberName::StringLiteral(sloc, lit) => {
                self.string_lit(sloc, lit)
            }
        }
    }

    fn convert_declare_namespace(
        &self,
        loc: &Loc,
        dn: &statement::DeclareNamespace<Loc, Loc>,
        extra_mods: &[Kind],
    ) -> P<Node> {
        let mut mods = extra_mods.to_vec();
        if !dn.implicit_declare
            && self.has_declare_keyword(loc)
            && !mods.contains(&Kind::DeclareKeyword)
        {
            mods.push(Kind::DeclareKeyword);
        }
        // Check for dotted namespace `namespace A.B.C { ... }` represented as a nested DeclareNamespace.
        let body_node = if let (statement::declare_namespace::Id::Local(outer_id), [only_stmt]) =
            (&dn.id, dn.body.1.body.as_ref())
            && let statement::StatementInner::DeclareNamespace {
                loc: inner_loc,
                inner: inner_dn,
            } = only_stmt.deref()
            && {
                let outer_end =
                    self.range(&outer_id.loc).end().source_offset().unwrap_or(0) as usize;
                let inner_start = self.range(inner_loc).pos().source_offset().unwrap_or(0) as usize;
                outer_end <= inner_start
                    && inner_start <= self.source_text.len()
                    && self.source_text[outer_end..inner_start].contains('.')
            } {
            let nested =
                self.convert_declare_namespace(inner_loc, inner_dn, &[Kind::ExportKeyword]);
            nested.set_flags(nested.flags() | NodeFlags::NestedNamespace);
            nested
        } else {
            let body_stmts = self.convert_statement_list(&dn.body.1.body);
            self.with_loc(
                self.f.new_module_block(self.node_list(body_stmts)),
                &dn.body.0,
            )
        };
        match &dn.id {
            statement::declare_namespace::Id::Global(id) => {
                let node = self.f.new_module_declaration(
                    self.modifiers(&mods),
                    Kind::GlobalKeyword,
                    self.ident(id),
                    None,
                    Some(body_node),
                );
                self.with_loc(node, loc)
            }
            statement::declare_namespace::Id::Local(id) => {
                let kw = match dn.keyword {
                    statement::declare_namespace::Keyword::Namespace => Kind::NamespaceKeyword,
                    statement::declare_namespace::Keyword::Module => Kind::ModuleKeyword,
                };
                let node = self.f.new_module_declaration(
                    self.modifiers(&mods),
                    kw,
                    self.ident(id),
                    None,
                    Some(body_node),
                );
                self.with_loc(node, loc)
            }
        }
    }

    fn convert_import_decl(
        &self,
        loc: &Loc,
        imp: &statement::ImportDeclaration<Loc, Loc>,
    ) -> P<Node> {
        let phase_mod = match (imp.import_kind, imp.phase) {
            (statement::ImportKind::ImportType, _) => Kind::TypeKeyword,
            (_, Some(statement::ImportPhase::Defer)) => Kind::DeferKeyword,
            _ => Kind::Unknown,
        };
        let default_name = imp.default.as_ref().map(|d| self.ident(&d.identifier));
        let named_bindings = imp.specifiers.as_ref().map(|sp| match sp {
            statement::import_declaration::Specifier::ImportNamespaceSpecifier((nsloc, id)) => {
                self.with_loc(self.f.new_namespace_import(self.ident(id)), nsloc)
            }
            statement::import_declaration::Specifier::ImportNamedSpecifiers(specs) => {
                let nodes: Vec<P<Node>> = specs
                    .iter()
                    .map(|s| {
                        let is_type_only = s.kind == Some(statement::ImportKind::ImportType);
                        let (prop_name, local_name) = match &s.local {
                            Some(local) if local.name != s.remote.name => {
                                (Some(self.ident(&s.remote)), self.ident(local))
                            }
                            Some(local) => (None, self.ident(local)),
                            None => (None, self.ident(&s.remote)),
                        };
                        let node = self
                            .f
                            .new_import_specifier(is_type_only, prop_name, local_name);
                        self.with_loc(node, &s.remote.loc)
                    })
                    .collect();
                self.f.new_named_imports(self.node_list(nodes))
            }
        });
        let clause = if default_name.is_some() || named_bindings.is_some() {
            Some(
                self.f
                    .new_import_clause(phase_mod, default_name, named_bindings),
            )
        } else {
            None
        };
        let source = self.string_lit(&imp.source.0, &imp.source.1);
        let attrs = imp.attributes.as_ref().map(|(aloc, list)| {
            let items: Vec<P<Node>> = list
                .iter()
                .map(|a| {
                    let name = match &a.key {
                        statement::import_declaration::ImportAttributeKey::Identifier(id) => {
                            self.ident(id)
                        }
                        statement::import_declaration::ImportAttributeKey::StringLiteral(
                            kloc,
                            sl,
                        ) => self.string_lit(kloc, sl),
                    };
                    let val = self.string_lit(&a.value.0, &a.value.1);
                    self.with_loc(self.f.new_import_attribute(Some(name), val), &a.loc)
                })
                .collect();
            self.with_loc(
                self.f
                    .new_import_attributes(Kind::WithKeyword, self.node_list(items), false),
                aloc,
            )
        });
        self.with_loc(
            self.f.new_import_declaration(None, clause, source, attrs),
            loc,
        )
    }

    fn convert_export_named_decl(
        &self,
        loc: &Loc,
        exp: &statement::ExportNamedDeclaration<Loc, Loc>,
    ) -> P<Node> {
        if let Some(decl) = &exp.declaration {
            let node = self.convert_statement_with_extra_mods(decl, &[Kind::ExportKeyword]);
            return self.with_loc(node, loc);
        }
        let is_type_only = exp.export_kind == statement::ExportKind::ExportType;
        let export_clause = exp.specifiers.as_ref().and_then(|sp| match sp {
            statement::export_named_declaration::Specifier::ExportSpecifiers(specs) => {
                let nodes: Vec<P<Node>> = specs
                    .iter()
                    .map(|s| {
                        let spec_type_only = s.export_kind == statement::ExportKind::ExportType;
                        let (prop_name, name) = match &s.exported {
                            Some(exported) if exported.name != s.local.name => {
                                (Some(self.ident(&s.local)), self.ident(exported))
                            }
                            Some(exported) => (None, self.ident(exported)),
                            None => (None, self.ident(&s.local)),
                        };
                        self.with_loc(
                            self.f.new_export_specifier(spec_type_only, prop_name, name),
                            &s.loc,
                        )
                    })
                    .collect();
                Some(self.f.new_named_exports(self.node_list(nodes)))
            }
            statement::export_named_declaration::Specifier::ExportBatchSpecifier(batch) => batch
                .specifier
                .as_ref()
                .map(|id| self.with_loc(self.f.new_namespace_export(self.ident(id)), &batch.loc)),
        });
        let source = exp
            .source
            .as_ref()
            .map(|(sloc, lit)| self.string_lit(sloc, lit));
        let export_clause = if export_clause.is_none() && source.is_none() {
            Some(self.f.new_named_exports(self.node_list(Vec::new())))
        } else {
            export_clause
        };
        self.with_loc(
            self.f
                .new_export_declaration(None, is_type_only, export_clause, source, None),
            loc,
        )
    }

    fn convert_export_default_decl(
        &self,
        loc: &Loc,
        exp: &statement::ExportDefaultDeclaration<Loc, Loc>,
    ) -> P<Node> {
        match &exp.declaration {
            statement::export_default_declaration::Declaration::Declaration(stmt) => {
                let node = self.convert_statement_with_extra_mods(
                    stmt,
                    &[Kind::ExportKeyword, Kind::DefaultKeyword],
                );
                self.with_loc(node, loc)
            }
            statement::export_default_declaration::Declaration::Expression(e) => {
                let expr = self.convert_expr(e);
                self.with_loc(self.f.new_export_assignment(None, false, None, expr), loc)
            }
        }
    }

    fn convert_declare_export_decl(
        &self,
        loc: &Loc,
        exp: &statement::DeclareExportDeclaration<Loc, Loc>,
    ) -> P<Node> {
        let mut mods = vec![Kind::ExportKeyword];
        if exp.default.is_some() {
            mods.push(Kind::DefaultKeyword);
        }
        if self.has_declare_keyword(loc) {
            mods.push(Kind::DeclareKeyword);
        }
        if let Some(decl) = &exp.declaration {
            return match decl {
                statement::declare_export_declaration::Declaration::Variable {
                    loc: dloc,
                    declaration,
                } => {
                    let vd = statement::VariableDeclaration {
                        declarations: declaration.declarations.clone(),
                        kind: declaration.kind,
                        comments: None,
                    };
                    let list = self.convert_var_decl_list(dloc, &vd);
                    self.with_loc(
                        self.f.new_variable_statement(self.modifiers(&mods), list),
                        loc,
                    )
                }
                statement::declare_export_declaration::Declaration::Function {
                    loc: dloc,
                    declaration,
                } => self.with_loc(self.convert_declare_function(dloc, declaration, &mods), loc),
                statement::declare_export_declaration::Declaration::Class {
                    loc: dloc,
                    declaration,
                } => self.convert_declare_class(dloc, declaration, &mods),
                statement::declare_export_declaration::Declaration::Interface {
                    loc: dloc,
                    declaration,
                } => self.convert_interface_decl(dloc, declaration, &mods),
                statement::declare_export_declaration::Declaration::NamedType {
                    loc: dloc,
                    declaration,
                } => {
                    let tparams = self.convert_type_params_opt(declaration.tparams.as_ref());
                    let ty = self.convert_type(&declaration.right);
                    self.with_loc(
                        self.f.new_type_alias_declaration(
                            self.modifiers(&mods),
                            self.ident(&declaration.id),
                            tparams,
                            Some(ty),
                        ),
                        dloc,
                    )
                }
                statement::declare_export_declaration::Declaration::NamedOpaqueType {
                    loc: dloc,
                    declaration,
                } => {
                    let tparams = self.convert_type_params_opt(declaration.tparams.as_ref());
                    let ty = declaration
                        .impl_type
                        .as_ref()
                        .or(declaration.upper_bound.as_ref())
                        .map(|t| self.convert_type(t))
                        .unwrap_or_else(|| self.keyword_type(Kind::UnknownKeyword, dloc));
                    self.with_loc(
                        self.f.new_type_alias_declaration(
                            self.modifiers(&mods),
                            self.ident(&declaration.id),
                            tparams,
                            Some(ty),
                        ),
                        dloc,
                    )
                }
                statement::declare_export_declaration::Declaration::Enum {
                    loc: dloc,
                    declaration,
                } => self.convert_enum_decl(dloc, declaration, &mods),
                statement::declare_export_declaration::Declaration::Namespace {
                    loc: dloc,
                    declaration,
                } => self.convert_declare_namespace(dloc, declaration, &mods),
                statement::declare_export_declaration::Declaration::Component {
                    loc: dloc,
                    declaration,
                } => {
                    let tparams = self.convert_type_params_opt(declaration.tparams.as_ref());
                    self.with_loc(
                        self.f.new_function_declaration(
                            self.modifiers(&mods),
                            None,
                            Some(self.ident(&declaration.id)),
                            tparams,
                            Some(self.node_list(Vec::new())),
                            Some(self.keyword_type(Kind::AnyKeyword, dloc)),
                            None,
                            None,
                        ),
                        dloc,
                    )
                }
                statement::declare_export_declaration::Declaration::DefaultType { type_ } => {
                    let ty = self.convert_type(type_);
                    let expr = self.f.new_as_expression(
                        self.f.new_keyword_expression(Kind::UndefinedKeyword),
                        ty,
                    );
                    self.with_loc(self.f.new_export_assignment(None, false, None, expr), loc)
                }
            };
        }
        let source = exp
            .source
            .as_ref()
            .map(|(sloc, lit)| self.string_lit(sloc, lit));
        let export_clause = exp.specifiers.as_ref().and_then(|sp| match sp {
            statement::export_named_declaration::Specifier::ExportSpecifiers(specs) => {
                let nodes: Vec<P<Node>> = specs
                    .iter()
                    .map(|s| {
                        let (prop_name, name) = match &s.exported {
                            Some(exported) if exported.name != s.local.name => {
                                (Some(self.ident(&s.local)), self.ident(exported))
                            }
                            Some(exported) => (None, self.ident(exported)),
                            None => (None, self.ident(&s.local)),
                        };
                        self.with_loc(self.f.new_export_specifier(false, prop_name, name), &s.loc)
                    })
                    .collect();
                Some(self.f.new_named_exports(self.node_list(nodes)))
            }
            statement::export_named_declaration::Specifier::ExportBatchSpecifier(batch) => batch
                .specifier
                .as_ref()
                .map(|id| self.with_loc(self.f.new_namespace_export(self.ident(id)), &batch.loc)),
        });
        self.with_loc(
            self.f
                .new_export_declaration(None, false, export_clause, source, None),
            loc,
        )
    }

    fn convert_expr(&self, expr: &expression::Expression<Loc, Loc>) -> P<Node> {
        use expression::ExpressionInner;
        match expr.deref() {
            ExpressionInner::Identifier { inner, .. } => self.ident(inner),
            ExpressionInner::This { loc, .. } => {
                self.with_loc(self.f.new_keyword_expression(Kind::ThisKeyword), loc)
            }
            ExpressionInner::Super { loc, .. } => {
                self.with_loc(self.f.new_keyword_expression(Kind::SuperKeyword), loc)
            }
            ExpressionInner::NullLiteral { loc, .. } => {
                self.with_loc(self.f.new_token(Kind::NullKeyword), loc)
            }
            ExpressionInner::BooleanLiteral { loc, inner } => self.with_loc(
                self.f.new_token(if inner.value {
                    Kind::TrueKeyword
                } else {
                    Kind::FalseKeyword
                }),
                loc,
            ),
            ExpressionInner::StringLiteral { loc, inner } => self.string_lit(loc, inner),
            ExpressionInner::NumberLiteral { loc, inner } => self.number_lit(loc, inner),
            ExpressionInner::BigIntLiteral { loc, inner } => self.bigint_lit(loc, inner),
            ExpressionInner::RegExpLiteral { loc, inner } => {
                let text = if inner.raw.is_empty() {
                    format!("/{}/{}", inner.pattern, inner.flags)
                } else {
                    inner.raw.to_string()
                };
                self.with_loc(
                    self.f
                        .new_regular_expression_literal(alloc_str(&text), TokenFlags::None),
                    loc,
                )
            }
            ExpressionInner::ModuleRefLiteral { loc, inner } => self.with_loc(
                self.f
                    .new_string_literal(alloc_str(inner.value.as_str()), TokenFlags::None),
                loc,
            ),
            ExpressionInner::Array { loc, inner } => {
                let elems: Vec<P<Node>> = inner
                    .elements
                    .iter()
                    .map(|el| match el {
                        expression::ArrayElement::Expression(e) => self.convert_expr(e),
                        expression::ArrayElement::Spread(s) => {
                            let arg = self.convert_expr(&s.argument);
                            self.with_loc(self.f.new_spread_element(arg), &s.loc)
                        }
                        expression::ArrayElement::Hole(hloc) => {
                            self.with_loc(self.f.new_omitted_expression(), hloc)
                        }
                    })
                    .collect();
                self.with_loc(
                    self.f
                        .new_array_literal_expression(self.node_list(elems), false),
                    loc,
                )
            }
            ExpressionInner::Object { loc, inner } => {
                let props: Vec<P<Node>> = inner
                    .properties
                    .iter()
                    .map(|p| self.convert_object_property(p))
                    .collect();
                self.with_loc(
                    self.f
                        .new_object_literal_expression(self.node_list(props), true),
                    loc,
                )
            }
            ExpressionInner::Function { loc, inner } => {
                let mods = if inner.async_ {
                    self.modifiers(&[Kind::AsyncKeyword])
                } else {
                    None
                };
                let asterisk = inner
                    .generator
                    .then(|| self.f.new_token(Kind::AsteriskToken));
                let name = inner.id.as_ref().map(|id| self.ident(id));
                let tparams = self.convert_type_params_opt(inner.tparams.as_ref());
                let params = self.convert_function_params(&inner.params);
                let ret = self.convert_function_return(&inner.return_);
                let body = match &inner.body {
                    function::Body::BodyBlock((bloc, blk)) => Some(self.convert_block(bloc, blk)),
                    function::Body::BodyExpression(e) => {
                        let rs = self.f.new_return_statement(Some(self.convert_expr(e)));
                        Some(self.f.new_block(self.node_list(vec![rs]), false))
                    }
                };
                self.with_loc(
                    self.f.new_function_expression(
                        mods,
                        asterisk,
                        name,
                        tparams,
                        Some(params),
                        ret,
                        None,
                        body,
                    ),
                    loc,
                )
            }
            ExpressionInner::ArrowFunction { loc, inner } => {
                let mods = if inner.async_ {
                    self.modifiers(&[Kind::AsyncKeyword])
                } else {
                    None
                };
                let tparams = self.convert_type_params_opt(inner.tparams.as_ref());
                let params = self.convert_function_params(&inner.params);
                let ret = self.convert_function_return(&inner.return_);
                let body = match &inner.body {
                    function::Body::BodyBlock((bloc, blk)) => self.convert_block(bloc, blk),
                    function::Body::BodyExpression(e) => self.convert_expr(e),
                };
                let eq_gt = self.f.new_token(Kind::EqualsGreaterThanToken);
                let search_from = ret
                    .and_then(|r| r.end().source_offset())
                    .or_else(|| self.range(&inner.params.loc).end().source_offset())
                    .or_else(|| self.range(loc).pos().source_offset())
                    .unwrap_or(0) as usize;
                let search_to = body
                    .pos()
                    .source_offset()
                    .unwrap_or(self.text_len)
                    .min(self.text_len) as usize;
                if search_from <= search_to && search_to <= self.source_text.len() {
                    if let Some(rel) = self.source_text[search_from..search_to].find("=>") {
                        // In `tsrs_ast`, token `pos` includes leading trivia (from end of prior token)
                        // so `tsrs_scanner` sees whether a line terminator precedes `=>`.
                        let arrow_end = (search_from + rel + 2) as u32;
                        eq_gt.set_loc(TextRange::new(search_from as u32, arrow_end));
                    }
                }
                self.with_loc(
                    self.f.new_arrow_function(
                        mods,
                        tparams,
                        Some(params),
                        ret,
                        None,
                        Some(eq_gt),
                        Some(body),
                    ),
                    loc,
                )
            }
            ExpressionInner::Class { loc, inner } => self.convert_class(loc, inner, true, &[]),
            ExpressionInner::Unary { loc, inner } => {
                let arg = self.convert_expr(&inner.argument);
                let node = match inner.operator {
                    expression::UnaryOperator::Minus => {
                        self.f.new_prefix_unary_expression(Kind::MinusToken, arg)
                    }
                    expression::UnaryOperator::Plus => {
                        self.f.new_prefix_unary_expression(Kind::PlusToken, arg)
                    }
                    expression::UnaryOperator::Not => self
                        .f
                        .new_prefix_unary_expression(Kind::ExclamationToken, arg),
                    expression::UnaryOperator::BitNot => {
                        self.f.new_prefix_unary_expression(Kind::TildeToken, arg)
                    }
                    expression::UnaryOperator::Typeof => self.f.new_type_of_expression(arg),
                    expression::UnaryOperator::Void => self.f.new_void_expression(arg),
                    expression::UnaryOperator::Delete => self.f.new_delete_expression(arg),
                    expression::UnaryOperator::Await => self.f.new_await_expression(arg),
                    expression::UnaryOperator::Nonnull => {
                        self.f.new_non_null_expression(arg, NodeFlags::None)
                    }
                };
                self.with_loc(node, loc)
            }
            ExpressionInner::Update { loc, inner } => {
                let arg = self.convert_expr(&inner.argument);
                let op = match inner.operator {
                    expression::UpdateOperator::Increment => Kind::PlusPlusToken,
                    expression::UpdateOperator::Decrement => Kind::MinusMinusToken,
                };
                let node = if inner.prefix {
                    self.f.new_prefix_unary_expression(op, arg)
                } else {
                    self.f.new_postfix_unary_expression(arg, op)
                };
                self.with_loc(node, loc)
            }
            ExpressionInner::Binary { loc, inner } => {
                let left = self.convert_expr(&inner.left);
                let right = self.convert_expr(&inner.right);
                let op = match inner.operator {
                    expression::BinaryOperator::Equal => Kind::EqualsEqualsToken,
                    expression::BinaryOperator::NotEqual => Kind::ExclamationEqualsToken,
                    expression::BinaryOperator::StrictEqual => Kind::EqualsEqualsEqualsToken,
                    expression::BinaryOperator::StrictNotEqual => {
                        Kind::ExclamationEqualsEqualsToken
                    }
                    expression::BinaryOperator::LessThan => Kind::LessThanToken,
                    expression::BinaryOperator::LessThanEqual => Kind::LessThanEqualsToken,
                    expression::BinaryOperator::GreaterThan => Kind::GreaterThanToken,
                    expression::BinaryOperator::GreaterThanEqual => Kind::GreaterThanEqualsToken,
                    expression::BinaryOperator::LShift => Kind::LessThanLessThanToken,
                    expression::BinaryOperator::RShift => Kind::GreaterThanGreaterThanToken,
                    expression::BinaryOperator::RShift3 => {
                        Kind::GreaterThanGreaterThanGreaterThanToken
                    }
                    expression::BinaryOperator::Plus => Kind::PlusToken,
                    expression::BinaryOperator::Minus => Kind::MinusToken,
                    expression::BinaryOperator::Mult => Kind::AsteriskToken,
                    expression::BinaryOperator::Exp => Kind::AsteriskAsteriskToken,
                    expression::BinaryOperator::Div => Kind::SlashToken,
                    expression::BinaryOperator::Mod => Kind::PercentToken,
                    expression::BinaryOperator::BitOr => Kind::BarToken,
                    expression::BinaryOperator::Xor => Kind::CaretToken,
                    expression::BinaryOperator::BitAnd => Kind::AmpersandToken,
                    expression::BinaryOperator::In => Kind::InKeyword,
                    expression::BinaryOperator::Instanceof => Kind::InstanceOfKeyword,
                };
                self.with_loc(
                    self.f
                        .new_binary_expression(None, left, None, self.f.new_token(op), right),
                    loc,
                )
            }
            ExpressionInner::Logical { loc, inner } => {
                let is_nullish =
                    matches!(inner.operator, expression::LogicalOperator::NullishCoalesce);
                let needs_paren = |child: &ast::expression::Expression<Loc, Loc>| match &**child {
                    ExpressionInner::Logical { inner: c, .. } => {
                        let child_nullish =
                            matches!(c.operator, expression::LogicalOperator::NullishCoalesce);
                        is_nullish != child_nullish
                    }
                    _ => false,
                };
                let mut left = self.convert_expr(&inner.left);
                if needs_paren(&inner.left) {
                    left = self.f.new_parenthesized_expression(left);
                }
                let mut right = self.convert_expr(&inner.right);
                if needs_paren(&inner.right) {
                    right = self.f.new_parenthesized_expression(right);
                }
                let op = match inner.operator {
                    expression::LogicalOperator::Or => Kind::BarBarToken,
                    expression::LogicalOperator::And => Kind::AmpersandAmpersandToken,
                    expression::LogicalOperator::NullishCoalesce => Kind::QuestionQuestionToken,
                };
                self.with_loc(
                    self.f
                        .new_binary_expression(None, left, None, self.f.new_token(op), right),
                    loc,
                )
            }
            ExpressionInner::Assignment { loc, inner } => {
                let left = self.convert_pattern_as_expr(&inner.left);
                let right = self.convert_expr(&inner.right);
                let op = match inner.operator {
                    None => Kind::EqualsToken,
                    Some(expression::AssignmentOperator::PlusAssign) => Kind::PlusEqualsToken,
                    Some(expression::AssignmentOperator::MinusAssign) => Kind::MinusEqualsToken,
                    Some(expression::AssignmentOperator::MultAssign) => Kind::AsteriskEqualsToken,
                    Some(expression::AssignmentOperator::ExpAssign) => {
                        Kind::AsteriskAsteriskEqualsToken
                    }
                    Some(expression::AssignmentOperator::DivAssign) => Kind::SlashEqualsToken,
                    Some(expression::AssignmentOperator::ModAssign) => Kind::PercentEqualsToken,
                    Some(expression::AssignmentOperator::LShiftAssign) => {
                        Kind::LessThanLessThanEqualsToken
                    }
                    Some(expression::AssignmentOperator::RShiftAssign) => {
                        Kind::GreaterThanGreaterThanEqualsToken
                    }
                    Some(expression::AssignmentOperator::RShift3Assign) => {
                        Kind::GreaterThanGreaterThanGreaterThanEqualsToken
                    }
                    Some(expression::AssignmentOperator::BitOrAssign) => Kind::BarEqualsToken,
                    Some(expression::AssignmentOperator::BitXorAssign) => Kind::CaretEqualsToken,
                    Some(expression::AssignmentOperator::BitAndAssign) => {
                        Kind::AmpersandEqualsToken
                    }
                    Some(expression::AssignmentOperator::NullishAssign) => {
                        Kind::QuestionQuestionEqualsToken
                    }
                    Some(expression::AssignmentOperator::AndAssign) => {
                        Kind::AmpersandAmpersandEqualsToken
                    }
                    Some(expression::AssignmentOperator::OrAssign) => Kind::BarBarEqualsToken,
                };
                self.with_loc(
                    self.f
                        .new_binary_expression(None, left, None, self.f.new_token(op), right),
                    loc,
                )
            }
            ExpressionInner::Conditional { loc, inner } => {
                let cond = self.convert_expr(&inner.test);
                let t = self.convert_expr(&inner.consequent);
                let f = self.convert_expr(&inner.alternate);
                self.with_loc(
                    self.f.new_conditional_expression(
                        cond,
                        self.f.new_token(Kind::QuestionToken),
                        t,
                        self.f.new_token(Kind::ColonToken),
                        f,
                    ),
                    loc,
                )
            }
            ExpressionInner::Sequence { loc, inner } => {
                let mut iter = inner.expressions.iter();
                let Some(first) = iter.next() else {
                    return self.with_loc(self.f.new_omitted_expression(), loc);
                };
                let mut acc = self.convert_expr(first);
                for next in iter {
                    let right = self.convert_expr(next);
                    acc = self.with_loc(
                        self.f.new_binary_expression(
                            None,
                            acc,
                            None,
                            self.f.new_token(Kind::CommaToken),
                            right,
                        ),
                        loc,
                    );
                }
                acc
            }
            ExpressionInner::Call { loc, inner } => {
                self.convert_call_expr(loc, inner, None, NodeFlags::None)
            }
            ExpressionInner::OptionalCall { loc, inner } => match &inner.optional {
                expression::OptionalCallKind::Optional => self.convert_call_expr(
                    loc,
                    &inner.call,
                    Some(self.f.new_token(Kind::QuestionDotToken)),
                    NodeFlags::OptionalChain,
                ),
                expression::OptionalCallKind::NonOptional => {
                    self.convert_call_expr(loc, &inner.call, None, NodeFlags::OptionalChain)
                }
                expression::OptionalCallKind::AssertNonnull { assertion_loc } => {
                    let callee = self.convert_expr(&inner.call.callee);
                    let non_null = self.with_loc(
                        self.f.new_non_null_expression(callee, NodeFlags::None),
                        assertion_loc,
                    );
                    let targs = self.convert_call_type_args_opt(inner.call.targs.as_ref());
                    let args = self.convert_arg_list(&inner.call.arguments);
                    self.with_loc(
                        self.f
                            .new_call_expression(non_null, None, targs, args, NodeFlags::None),
                        loc,
                    )
                }
            },
            ExpressionInner::New { loc, inner } => {
                let callee = self.convert_expr(&inner.callee);
                let targs = self.convert_call_type_args_opt(inner.targs.as_ref());
                let args = inner.arguments.as_ref().map(|a| self.convert_arg_list(a));
                self.with_loc(self.f.new_new_expression(callee, targs, args), loc)
            }
            ExpressionInner::Member { loc, inner } => {
                self.convert_member_expr(loc, inner, None, NodeFlags::None)
            }
            ExpressionInner::OptionalMember { loc, inner } => match &inner.optional {
                expression::OptionalMemberKind::Optional => self.convert_member_expr(
                    loc,
                    &inner.member,
                    Some(self.f.new_token(Kind::QuestionDotToken)),
                    NodeFlags::OptionalChain,
                ),
                expression::OptionalMemberKind::NonOptional => {
                    self.convert_member_expr(loc, &inner.member, None, NodeFlags::OptionalChain)
                }
                expression::OptionalMemberKind::AssertNonnull { assertion_loc } => {
                    let obj = self.convert_expr(&inner.member.object);
                    let non_null = self.with_loc(
                        self.f.new_non_null_expression(obj, NodeFlags::None),
                        assertion_loc,
                    );
                    self.build_member_with_obj(
                        loc,
                        non_null,
                        &inner.member.property,
                        None,
                        NodeFlags::None,
                    )
                }
            },
            ExpressionInner::TemplateLiteral { loc, inner } => {
                self.convert_template_literal(loc, inner)
            }
            ExpressionInner::TaggedTemplate { loc, inner } => {
                let tag = self.convert_expr(&inner.tag);
                let targs = self.convert_call_type_args_opt(inner.targs.as_ref());
                let template = self.convert_template_literal(&inner.quasi.0, &inner.quasi.1);
                self.with_loc(
                    self.f.new_tagged_template_expression(
                        tag,
                        None,
                        targs,
                        template,
                        NodeFlags::None,
                    ),
                    loc,
                )
            }
            ExpressionInner::Yield { loc, inner } => {
                let asterisk = inner
                    .delegate
                    .then(|| self.f.new_token(Kind::AsteriskToken));
                let arg = inner.argument.as_ref().map(|e| self.convert_expr(e));
                self.with_loc(self.f.new_yield_expression(asterisk, arg), loc)
            }
            ExpressionInner::AsExpression { loc, inner } => {
                let e = self.convert_expr(&inner.expression);
                let ty = self.convert_type(&inner.annot.annotation);
                let start = self.range(loc).pos().source_offset().unwrap_or(0) as usize;
                let is_angle = self
                    .source_text
                    .get(start..)
                    .is_some_and(|s| s.trim_start().starts_with('<'));
                let node = if is_angle {
                    self.f.new_type_assertion(ty, e)
                } else {
                    self.f.new_as_expression(e, ty)
                };
                self.with_loc(node, loc)
            }
            ExpressionInner::AsConstExpression { loc, inner } => {
                let e = self.convert_expr(&inner.expression);
                let const_ty = self
                    .f
                    .new_type_reference_node(self.ident_str("const", loc), None);
                let start = self.range(loc).pos().source_offset().unwrap_or(0) as usize;
                let is_angle = self
                    .source_text
                    .get(start..)
                    .is_some_and(|s| s.trim_start().starts_with('<'));
                let node = if is_angle {
                    self.f.new_type_assertion(const_ty, e)
                } else {
                    self.f.new_as_expression(e, const_ty)
                };
                self.with_loc(node, loc)
            }
            ExpressionInner::TSSatisfies { loc, inner } => {
                let e = self.convert_expr(&inner.expression);
                let ty = self.convert_type(&inner.annot.annotation);
                self.with_loc(self.f.new_satisfies_expression(e, ty), loc)
            }
            ExpressionInner::TypeCast { loc, inner } => {
                // Angle-bracket `<T>expr` or Flow `(expr: T)` -> AsExpression / TypeAssertion
                let e = self.convert_expr(&inner.expression);
                let ty = self.convert_type(&inner.annot.annotation);
                let range = self.range(loc);
                let starts_with_lt = range
                    .pos()
                    .source_offset()
                    .and_then(|p| self.source_text.as_bytes().get(p as usize))
                    .is_some_and(|&b| b == b'<');
                if starts_with_lt {
                    self.with_loc(self.f.new_type_assertion(ty, e), loc)
                } else {
                    self.with_loc(self.f.new_as_expression(e, ty), loc)
                }
            }
            ExpressionInner::MetaProperty { loc, inner } => {
                let kw = match inner.meta.name.as_str() {
                    "new" => Kind::NewKeyword,
                    _ => {
                        self.has_import_meta.set(true);
                        Kind::ImportKeyword
                    }
                };
                self.with_loc(
                    self.f.new_meta_property(kw, self.ident(&inner.property)),
                    loc,
                )
            }
            ExpressionInner::Import { loc, inner } => {
                self.has_dynamic_import.set(true);
                let callee = match inner.phase {
                    Some(statement::ImportPhase::Defer) => self.f.new_property_access_expression(
                        self.f.new_keyword_expression(Kind::ImportKeyword),
                        None,
                        self.ident_str("defer", loc),
                        NodeFlags::None,
                    ),
                    None => self.f.new_keyword_expression(Kind::ImportKeyword),
                };
                let mut args = vec![self.convert_expr(&inner.argument)];
                if let Some(opts) = &inner.options {
                    args.push(self.convert_expr(opts));
                }
                self.with_loc(
                    self.f.new_call_expression(
                        callee,
                        None,
                        None,
                        self.node_list(args),
                        NodeFlags::None,
                    ),
                    loc,
                )
            }
            ExpressionInner::JSXElement { loc, inner } => self.convert_jsx_element(loc, inner),
            ExpressionInner::JSXFragment { loc, inner } => self.convert_jsx_fragment(loc, inner),
            ExpressionInner::Record { loc, inner } => {
                let props: Vec<P<Node>> = inner
                    .properties
                    .1
                    .properties
                    .iter()
                    .map(|p| self.convert_object_property(p))
                    .collect();
                self.with_loc(
                    self.f
                        .new_object_literal_expression(self.node_list(props), true),
                    loc,
                )
            }
            ExpressionInner::Match { loc, .. } => {
                self.with_loc(self.f.new_keyword_expression(Kind::UndefinedKeyword), loc)
            }
        }
    }

    fn convert_call_expr(
        &self,
        loc: &Loc,
        call: &expression::Call<Loc, Loc>,
        qdot: Option<P<Node>>,
        flags: NodeFlags,
    ) -> P<Node> {
        let callee = self.convert_expr(&call.callee);
        let targs = self.convert_call_type_args_opt(call.targs.as_ref());
        let args = self.convert_arg_list(&call.arguments);
        self.with_loc(
            self.f.new_call_expression(callee, qdot, targs, args, flags),
            loc,
        )
    }

    fn convert_arg_list(&self, args: &expression::ArgList<Loc, Loc>) -> P<NodeList> {
        let nodes: Vec<P<Node>> = args
            .arguments
            .iter()
            .map(|a| match a {
                expression::ExpressionOrSpread::Expression(e) => self.convert_expr(e),
                expression::ExpressionOrSpread::Spread(s) => {
                    let arg = self.convert_expr(&s.argument);
                    self.with_loc(self.f.new_spread_element(arg), &s.loc)
                }
            })
            .collect();
        if nodes.is_empty() {
            // In `tsrs_checker`, `node.argument_list().end() == node.end()` signals an incomplete
            // call missing its closing `)` (disabling TS2554 arity checks!). Shrink empty `(...)`
            // range inside the parentheses so `list.end() < call.end()`.
            let r = self.range(&args.loc);
            let start = r.pos().source_offset().unwrap_or(0);
            let end = r.end().source_offset().unwrap_or(start).max(start);
            let inner = if end >= start + 2 {
                TextRange::new(start + 1, end - 1)
            } else {
                TextRange::new(start, start)
            };
            return self.node_list_with_range(nodes, inner);
        }
        self.node_list(nodes)
    }

    fn convert_member_expr(
        &self,
        loc: &Loc,
        mem: &expression::Member<Loc, Loc>,
        qdot: Option<P<Node>>,
        flags: NodeFlags,
    ) -> P<Node> {
        let obj = self.convert_expr(&mem.object);
        self.build_member_with_obj(loc, obj, &mem.property, qdot, flags)
    }

    fn build_member_with_obj(
        &self,
        loc: &Loc,
        obj: P<Node>,
        prop: &expression::member::Property<Loc, Loc>,
        qdot: Option<P<Node>>,
        flags: NodeFlags,
    ) -> P<Node> {
        let node = match prop {
            expression::member::Property::PropertyIdentifier(id) => self
                .f
                .new_property_access_expression(obj, qdot, self.ident(id), flags),
            expression::member::Property::PropertyPrivateName(pn) => self
                .f
                .new_property_access_expression(obj, qdot, self.private_ident(pn), flags),
            expression::member::Property::PropertyExpression(e) => {
                let idx = self.convert_expr(e);
                self.f.new_element_access_expression(obj, qdot, idx, flags)
            }
        };
        self.with_loc(node, loc)
    }

    fn convert_template_literal(
        &self,
        loc: &Loc,
        tl: &expression::TemplateLiteral<Loc, Loc>,
    ) -> P<Node> {
        if tl.expressions.is_empty() {
            let text = tl
                .quasis
                .first()
                .map(|q| q.value.cooked.as_str())
                .unwrap_or("");
            return self.with_loc(
                self.f
                    .new_no_substitution_template_literal(alloc_str(text), TokenFlags::None),
                loc,
            );
        }
        let head = match tl.quasis.first() {
            Some(q) => self.with_loc(
                self.f.new_template_head(
                    alloc_str(q.value.cooked.as_str()),
                    alloc_str(q.value.raw.as_str()),
                    TokenFlags::None,
                ),
                &q.loc,
            ),
            None => self.f.new_template_head("", "", TokenFlags::None),
        };
        let mut spans = Vec::with_capacity(tl.expressions.len());
        for (i, expr) in tl.expressions.iter().enumerate() {
            let e = self.convert_expr(expr);
            let q = tl.quasis.get(i + 1);
            let lit = match q {
                Some(q) => {
                    let n = if i + 1 == tl.expressions.len() {
                        self.f.new_template_tail(
                            alloc_str(q.value.cooked.as_str()),
                            alloc_str(q.value.raw.as_str()),
                            TokenFlags::None,
                        )
                    } else {
                        self.f.new_template_middle(
                            alloc_str(q.value.cooked.as_str()),
                            alloc_str(q.value.raw.as_str()),
                            TokenFlags::None,
                        )
                    };
                    self.with_loc(n, &q.loc)
                }
                None => self.f.new_template_tail("", "", TokenFlags::None),
            };
            spans.push(self.f.new_template_span(e, lit));
        }
        self.with_loc(
            self.f.new_template_expression(head, self.node_list(spans)),
            loc,
        )
    }

    fn convert_object_property(&self, prop: &expression::object::Property<Loc, Loc>) -> P<Node> {
        match prop {
            expression::object::Property::SpreadProperty(s) => {
                let arg = self.convert_expr(&s.argument);
                self.with_loc(self.f.new_spread_assignment(arg), &s.loc)
            }
            expression::object::Property::NormalProperty(np) => match np {
                expression::object::NormalProperty::Init {
                    loc,
                    key,
                    value,
                    shorthand,
                } => {
                    if *shorthand {
                        let name = self.convert_object_key(key);
                        self.with_loc(
                            self.f.new_shorthand_property_assignment(
                                None, name, None, None, None, None,
                            ),
                            loc,
                        )
                    } else {
                        let name = self.convert_object_key(key);
                        let init = self.convert_expr(value);
                        self.with_loc(
                            self.f.new_property_assignment(None, name, None, None, init),
                            loc,
                        )
                    }
                }
                expression::object::NormalProperty::Method { loc, key, value } => {
                    let func = &value.1;
                    let mods = if func.async_ {
                        self.modifiers(&[Kind::AsyncKeyword])
                    } else {
                        None
                    };
                    let asterisk = func
                        .generator
                        .then(|| self.f.new_token(Kind::AsteriskToken));
                    let tparams = self.convert_type_params_opt(func.tparams.as_ref());
                    let params = self.convert_function_params(&func.params);
                    let ret = self.convert_function_return(&func.return_);
                    let body = match &func.body {
                        function::Body::BodyBlock((bloc, blk)) => {
                            Some(self.convert_block(bloc, blk))
                        }
                        function::Body::BodyExpression(e) => {
                            let rs = self.f.new_return_statement(Some(self.convert_expr(e)));
                            Some(self.f.new_block(self.node_list(vec![rs]), false))
                        }
                    };
                    self.with_loc(
                        self.f.new_method_declaration(
                            mods,
                            asterisk,
                            self.convert_object_key(key),
                            None,
                            tparams,
                            Some(params),
                            ret,
                            None,
                            body,
                        ),
                        loc,
                    )
                }
                expression::object::NormalProperty::Get {
                    loc, key, value, ..
                } => {
                    let func = &value.1;
                    let tparams = self.convert_type_params_opt(func.tparams.as_ref());
                    let params = self.convert_function_params(&func.params);
                    let ret = self.convert_function_return(&func.return_);
                    let body = match &func.body {
                        function::Body::BodyBlock((bloc, blk)) => {
                            Some(self.convert_block(bloc, blk))
                        }
                        function::Body::BodyExpression(e) => {
                            let rs = self.f.new_return_statement(Some(self.convert_expr(e)));
                            Some(self.f.new_block(self.node_list(vec![rs]), false))
                        }
                    };
                    self.with_loc(
                        self.f.new_get_accessor_declaration(
                            None,
                            self.convert_object_key(key),
                            tparams,
                            Some(params),
                            ret,
                            None,
                            body,
                        ),
                        loc,
                    )
                }
                expression::object::NormalProperty::Set {
                    loc, key, value, ..
                } => {
                    let func = &value.1;
                    let tparams = self.convert_type_params_opt(func.tparams.as_ref());
                    let params = self.convert_function_params(&func.params);
                    let ret = self.convert_function_return(&func.return_);
                    let body = match &func.body {
                        function::Body::BodyBlock((bloc, blk)) => {
                            Some(self.convert_block(bloc, blk))
                        }
                        function::Body::BodyExpression(e) => {
                            let rs = self.f.new_return_statement(Some(self.convert_expr(e)));
                            Some(self.f.new_block(self.node_list(vec![rs]), false))
                        }
                    };
                    self.with_loc(
                        self.f.new_set_accessor_declaration(
                            None,
                            self.convert_object_key(key),
                            tparams,
                            Some(params),
                            ret,
                            None,
                            body,
                        ),
                        loc,
                    )
                }
            },
        }
    }

    fn convert_object_key(&self, key: &expression::object::Key<Loc, Loc>) -> P<Node> {
        match key {
            expression::object::Key::Identifier(id) => self.ident(id),
            expression::object::Key::StringLiteral((loc, lit)) => self.string_lit(loc, lit),
            expression::object::Key::NumberLiteral((loc, lit)) => self.number_lit(loc, lit),
            expression::object::Key::BigIntLiteral((loc, lit)) => self.bigint_lit(loc, lit),
            expression::object::Key::PrivateName(pn) => self.private_ident(pn),
            expression::object::Key::Computed(ck) => {
                let mut expr = self.convert_expr(&ck.expression);
                // Preserve parenthesized comma expression inside computed key `[(a, b)]` (avoids spurious TS1171).
                if matches!(
                    ck.expression.deref(),
                    expression::ExpressionInner::Sequence { .. }
                ) {
                    let cstart = self.range(&ck.loc).pos().source_offset().unwrap_or(0) as usize;
                    let cend = self
                        .range(&ck.loc)
                        .end()
                        .source_offset()
                        .unwrap_or(0)
                        .min(self.text_len) as usize;
                    if cstart < cend
                        && self
                            .source_text
                            .get(cstart..cend)
                            .and_then(|s| s.strip_prefix('['))
                            .is_some_and(|s| s.trim_start().starts_with('('))
                    {
                        expr = self.with_loc(
                            self.f.new_parenthesized_expression(expr),
                            ck.expression.loc(),
                        );
                    }
                }
                self.with_loc(self.f.new_computed_property_name(expr), &ck.loc)
            }
        }
    }

    fn convert_jsx_element(&self, loc: &Loc, el: &jsx::Element<Loc, Loc>) -> P<Node> {
        let tag = self.convert_jsx_name(&el.opening_element.name);
        let targs = self.convert_call_type_args_opt(el.opening_element.targs.as_ref());
        let attrs = self.convert_jsx_attrs(&el.opening_element.attributes);
        if el.opening_element.self_closing {
            return self.with_loc(self.f.new_jsx_self_closing_element(tag, targs, attrs), loc);
        }
        let opening = self.with_loc(
            self.f.new_jsx_opening_element(tag, targs, attrs),
            &el.opening_element.loc,
        );
        let children = self.convert_jsx_children(&el.children.1);
        let closing = match &el.closing_element {
            Some(c) => {
                let cname = self.convert_jsx_name(&c.name);
                self.with_loc(self.f.new_jsx_closing_element(cname), &c.loc)
            }
            None => {
                let cname = self.convert_jsx_name(&el.opening_element.name);
                self.f.new_jsx_closing_element(cname)
            }
        };
        self.with_loc(self.f.new_jsx_element(opening, children, closing), loc)
    }

    fn convert_jsx_fragment(&self, loc: &Loc, frag: &jsx::Fragment<Loc, Loc>) -> P<Node> {
        let open = self.with_loc(
            self.f.new_jsx_opening_fragment(),
            &frag.frag_opening_element,
        );
        let children = self.convert_jsx_children(&frag.frag_children.1);
        let close = self.with_loc(
            self.f.new_jsx_closing_fragment(),
            &frag.frag_closing_element,
        );
        self.with_loc(self.f.new_jsx_fragment(open, children, close), loc)
    }

    fn convert_jsx_name(&self, name: &jsx::Name<Loc, Loc>) -> P<Node> {
        match name {
            jsx::Name::Identifier(id) => self.ident_str(id.name.as_str(), &id.loc),
            jsx::Name::NamespacedName(ns) => self.with_loc(
                self.f.new_jsx_namespaced_name(
                    self.ident_str(ns.namespace.name.as_str(), &ns.namespace.loc),
                    self.ident_str(ns.name.name.as_str(), &ns.name.loc),
                ),
                &ns.loc,
            ),
            jsx::Name::MemberExpression(me) => self.convert_jsx_member_expr(me),
        }
    }

    fn convert_jsx_member_expr(&self, me: &jsx::MemberExpression<Loc, Loc>) -> P<Node> {
        let obj = match &me.object {
            jsx::member_expression::Object::Identifier(id) => {
                self.ident_str(id.name.as_str(), &id.loc)
            }
            jsx::member_expression::Object::MemberExpression(inner) => {
                self.convert_jsx_member_expr(inner)
            }
        };
        let prop = self.ident_str(me.property.name.as_str(), &me.property.loc);
        self.with_loc(
            self.f
                .new_property_access_expression(obj, None, prop, NodeFlags::None),
            &me.loc,
        )
    }

    fn convert_jsx_attrs(&self, attrs: &[jsx::OpeningAttribute<Loc, Loc>]) -> P<Node> {
        let props: Vec<P<Node>> = attrs
            .iter()
            .map(|a| match a {
                jsx::OpeningAttribute::Attribute(attr) => {
                    let name = match &attr.name {
                        jsx::attribute::Name::Identifier(id) => {
                            self.ident_str(id.name.as_str(), &id.loc)
                        }
                        jsx::attribute::Name::NamespacedName(ns) => self.with_loc(
                            self.f.new_jsx_namespaced_name(
                                self.ident_str(ns.namespace.name.as_str(), &ns.namespace.loc),
                                self.ident_str(ns.name.name.as_str(), &ns.name.loc),
                            ),
                            &ns.loc,
                        ),
                    };
                    let init = attr.value.as_ref().map(|v| match v {
                        jsx::attribute::Value::StringLiteral((sloc, lit)) => {
                            self.string_lit(sloc, lit)
                        }
                        jsx::attribute::Value::ExpressionContainer((eloc, ec)) => {
                            let e = match &ec.expression {
                                jsx::expression_container::Expression::Expression(e) => {
                                    Some(self.convert_expr(e))
                                }
                                jsx::expression_container::Expression::EmptyExpression => None,
                            };
                            self.with_loc(self.f.new_jsx_expression(None, e), eloc)
                        }
                    });
                    self.with_loc(self.f.new_jsx_attribute(name, init), &attr.loc)
                }
                jsx::OpeningAttribute::SpreadAttribute(sp) => {
                    let expr = self.convert_expr(&sp.argument);
                    self.with_loc(self.f.new_jsx_spread_attribute(expr), &sp.loc)
                }
            })
            .collect();
        self.f.new_jsx_attributes(self.node_list(props))
    }

    fn convert_jsx_children(&self, children: &[jsx::Child<Loc, Loc>]) -> P<NodeList> {
        let nodes: Vec<P<Node>> = children
            .iter()
            .map(|c| match c {
                jsx::Child::Element { loc, inner } => self.convert_jsx_element(loc, inner),
                jsx::Child::Fragment { loc, inner } => self.convert_jsx_fragment(loc, inner),
                jsx::Child::ExpressionContainer { loc, inner } => {
                    let e = match &inner.expression {
                        jsx::expression_container::Expression::Expression(e) => {
                            Some(self.convert_expr(e))
                        }
                        jsx::expression_container::Expression::EmptyExpression => None,
                    };
                    self.with_loc(self.f.new_jsx_expression(None, e), loc)
                }
                jsx::Child::SpreadChild { loc, inner } => {
                    let e = self.convert_expr(&inner.expression);
                    self.with_loc(
                        self.f.new_jsx_expression(
                            Some(self.f.new_token(Kind::DotDotDotToken)),
                            Some(e),
                        ),
                        loc,
                    )
                }
                jsx::Child::Text { loc, inner } => {
                    let only_ws = inner.value.chars().all(|ch| ch.is_whitespace());
                    self.with_loc(
                        self.f
                            .new_jsx_text(alloc_str(inner.value.as_str()), only_ws),
                        loc,
                    )
                }
            })
            .collect();
        self.node_list(nodes)
    }

    fn convert_function_params(&self, params: &function::Params<Loc, Loc>) -> P<NodeList> {
        let mut nodes = Vec::new();
        if let Some(this_p) = &params.this_ {
            let ty = self.convert_type(&this_p.annot.annotation);
            nodes.push(self.with_loc(
                self.f.new_parameter_declaration(
                    None,
                    None,
                    self.ident_str("this", &this_p.loc),
                    None,
                    Some(ty),
                    None,
                ),
                &this_p.loc,
            ));
        }
        for p in params.params.iter() {
            match p {
                function::Param::RegularParam {
                    loc,
                    argument,
                    default,
                } => {
                    let (name, ty, optional) = self.convert_pattern_to_binding_and_type(argument);
                    let q = optional.then(|| self.f.new_token(Kind::QuestionToken));
                    let init = default.as_ref().map(|e| self.convert_expr(e));
                    nodes.push(
                        self.with_loc(
                            self.f
                                .new_parameter_declaration(None, None, name, q, ty, init),
                            loc,
                        ),
                    );
                }
                function::Param::ParamProperty { loc, property } => {
                    let mut mod_nodes = Vec::new();
                    self.push_ts_accessibility_mod(&property.ts_accessibility, &mut mod_nodes);
                    if property.override_ {
                        mod_nodes.push(self.f.new_modifier(Kind::OverrideKeyword));
                    }
                    if property.variance.as_ref().is_some_and(|v| {
                        v.kind == VarianceKind::Readonly || v.kind == VarianceKind::Plus
                    }) {
                        mod_nodes.push(self.f.new_modifier(Kind::ReadonlyKeyword));
                    }
                    let name = self.convert_object_key(&property.key);
                    let q = property
                        .optional
                        .then(|| self.f.new_token(Kind::QuestionToken));
                    let ty = self.convert_annot_or_hint(&property.annot);
                    let init = match &property.value {
                        class::property::Value::Initialized(e) => Some(self.convert_expr(e)),
                        _ => None,
                    };
                    nodes.push(self.with_loc(
                        self.f.new_parameter_declaration(
                            self.modifiers_with_nodes(mod_nodes),
                            None,
                            name,
                            q,
                            ty,
                            init,
                        ),
                        loc,
                    ));
                }
            }
        }
        if let Some(rest) = &params.rest {
            let (name, ty, _) = self.convert_pattern_to_binding_and_type(&rest.argument);
            nodes.push(self.with_loc(
                self.f.new_parameter_declaration(
                    None,
                    Some(self.f.new_token(Kind::DotDotDotToken)),
                    name,
                    None,
                    ty,
                    None,
                ),
                &rest.loc,
            ));
        }
        self.node_list_with_range(nodes, self.range(&params.loc))
    }

    fn convert_function_return(&self, ret: &function::ReturnAnnot<Loc, Loc>) -> Option<P<Node>> {
        match ret {
            function::ReturnAnnot::Missing(_) => None,
            function::ReturnAnnot::Available(ann) => Some(self.convert_type(&ann.annotation)),
            function::ReturnAnnot::TypeGuard(tga) => Some(self.convert_type_guard(&tga.guard)),
        }
    }

    fn convert_type_guard(&self, tg: &types::TypeGuard<Loc, Loc>) -> P<Node> {
        let asserts_mod = match tg.kind {
            types::TypeGuardKind::Asserts => Some(self.f.new_token(Kind::AssertsKeyword)),
            types::TypeGuardKind::Default | types::TypeGuardKind::Implies => None,
        };
        let param_name = if tg.guard.0.name.as_str() == "this" {
            self.with_loc(self.f.new_this_type_node(), &tg.guard.0.loc)
        } else {
            self.ident(&tg.guard.0)
        };
        let guard_ty = tg.guard.1.as_ref().map(|t| self.convert_type(t));
        self.with_loc(
            self.f
                .new_type_predicate_node(asserts_mod, param_name, guard_ty),
            &tg.loc,
        )
    }

    fn convert_pattern_to_binding_and_type(
        &self,
        pat: &pattern::Pattern<Loc, Loc>,
    ) -> (P<Node>, Option<P<Node>>, bool) {
        match pat {
            pattern::Pattern::Identifier { inner, .. } => {
                let name = self.ident(&inner.name);
                let ty = self.convert_annot_or_hint(&inner.annot);
                (name, ty, inner.optional)
            }
            pattern::Pattern::Object { loc, inner } => {
                let elems: Vec<P<Node>> = inner
                    .properties
                    .iter()
                    .map(|p| match p {
                        pattern::object::Property::NormalProperty(np) => {
                            let (binding_name, _, _) =
                                self.convert_pattern_to_binding_and_type(&np.pattern);
                            let prop_name = if np.shorthand {
                                None
                            } else {
                                Some(self.convert_pattern_object_key(&np.key))
                            };
                            let init = np.default.as_ref().map(|e| self.convert_expr(e));
                            self.with_loc(
                                self.f.new_binding_element(
                                    None,
                                    prop_name,
                                    Some(binding_name),
                                    init,
                                ),
                                &np.loc,
                            )
                        }
                        pattern::object::Property::RestElement(re) => {
                            let (binding_name, _, _) =
                                self.convert_pattern_to_binding_and_type(&re.argument);
                            self.with_loc(
                                self.f.new_binding_element(
                                    Some(self.f.new_token(Kind::DotDotDotToken)),
                                    None,
                                    Some(binding_name),
                                    None,
                                ),
                                &re.loc,
                            )
                        }
                    })
                    .collect();
                let bp = self.with_loc(
                    self.f
                        .new_binding_pattern(Kind::ObjectBindingPattern, self.node_list(elems)),
                    loc,
                );
                let ty = self.convert_annot_or_hint(&inner.annot);
                (bp, ty, inner.optional)
            }
            pattern::Pattern::Array { loc, inner } => {
                let elems: Vec<P<Node>> = inner
                    .elements
                    .iter()
                    .map(|el| match el {
                        pattern::array::Element::NormalElement(ne) => {
                            let (binding_name, _, _) =
                                self.convert_pattern_to_binding_and_type(&ne.argument);
                            let init = ne.default.as_ref().map(|e| self.convert_expr(e));
                            self.with_loc(
                                self.f
                                    .new_binding_element(None, None, Some(binding_name), init),
                                &ne.loc,
                            )
                        }
                        pattern::array::Element::RestElement(re) => {
                            let (binding_name, _, _) =
                                self.convert_pattern_to_binding_and_type(&re.argument);
                            self.with_loc(
                                self.f.new_binding_element(
                                    Some(self.f.new_token(Kind::DotDotDotToken)),
                                    None,
                                    Some(binding_name),
                                    None,
                                ),
                                &re.loc,
                            )
                        }
                        pattern::array::Element::Hole(hloc) => {
                            self.with_loc(self.f.new_binding_element(None, None, None, None), hloc)
                        }
                    })
                    .collect();
                let bp = self.with_loc(
                    self.f
                        .new_binding_pattern(Kind::ArrayBindingPattern, self.node_list(elems)),
                    loc,
                );
                let ty = self.convert_annot_or_hint(&inner.annot);
                (bp, ty, inner.optional)
            }
            pattern::Pattern::Expression { inner, .. } => (self.convert_expr(inner), None, false),
        }
    }

    fn convert_pattern_as_expr(&self, pat: &pattern::Pattern<Loc, Loc>) -> P<Node> {
        match pat {
            pattern::Pattern::Identifier { inner, .. } => self.ident(&inner.name),
            pattern::Pattern::Expression { inner, .. } => self.convert_expr(inner),
            pattern::Pattern::Object { loc, inner } => {
                let props: Vec<P<Node>> = inner
                    .properties
                    .iter()
                    .map(|p| match p {
                        pattern::object::Property::NormalProperty(np) => {
                            if np.shorthand {
                                let name = self.convert_pattern_object_key(&np.key);
                                let (eq, init) = match &np.default {
                                    Some(d) => (
                                        Some(self.f.new_token(Kind::EqualsToken)),
                                        Some(self.convert_expr(d)),
                                    ),
                                    None => (None, None),
                                };
                                self.with_loc(
                                    self.f.new_shorthand_property_assignment(
                                        None, name, None, None, eq, init,
                                    ),
                                    &np.loc,
                                )
                            } else {
                                let name = self.convert_pattern_object_key(&np.key);
                                let mut rhs = self.convert_pattern_as_expr(&np.pattern);
                                if let Some(d) = &np.default {
                                    let d_expr = self.convert_expr(d);
                                    rhs = self.with_loc(
                                        self.f.new_binary_expression(
                                            None,
                                            rhs,
                                            None,
                                            self.f.new_token(Kind::EqualsToken),
                                            d_expr,
                                        ),
                                        &np.loc,
                                    );
                                }
                                self.with_loc(
                                    self.f.new_property_assignment(None, name, None, None, rhs),
                                    &np.loc,
                                )
                            }
                        }
                        pattern::object::Property::RestElement(re) => {
                            let arg = self.convert_pattern_as_expr(&re.argument);
                            self.with_loc(self.f.new_spread_assignment(arg), &re.loc)
                        }
                    })
                    .collect();
                self.with_loc(
                    self.f
                        .new_object_literal_expression(self.node_list(props), false),
                    loc,
                )
            }
            pattern::Pattern::Array { loc, inner } => {
                let elems: Vec<P<Node>> = inner
                    .elements
                    .iter()
                    .map(|el| match el {
                        pattern::array::Element::NormalElement(ne) => {
                            let mut e = self.convert_pattern_as_expr(&ne.argument);
                            if let Some(d) = &ne.default {
                                let d_expr = self.convert_expr(d);
                                e = self.with_loc(
                                    self.f.new_binary_expression(
                                        None,
                                        e,
                                        None,
                                        self.f.new_token(Kind::EqualsToken),
                                        d_expr,
                                    ),
                                    &ne.loc,
                                );
                            }
                            e
                        }
                        pattern::array::Element::RestElement(re) => {
                            let arg = self.convert_pattern_as_expr(&re.argument);
                            self.with_loc(self.f.new_spread_element(arg), &re.loc)
                        }
                        pattern::array::Element::Hole(hloc) => {
                            self.with_loc(self.f.new_omitted_expression(), hloc)
                        }
                    })
                    .collect();
                self.with_loc(
                    self.f
                        .new_array_literal_expression(self.node_list(elems), false),
                    loc,
                )
            }
        }
    }

    fn convert_pattern_object_key(&self, key: &pattern::object::Key<Loc, Loc>) -> P<Node> {
        match key {
            pattern::object::Key::Identifier(id) => self.ident(id),
            pattern::object::Key::StringLiteral((loc, lit)) => self.string_lit(loc, lit),
            pattern::object::Key::NumberLiteral((loc, lit)) => self.number_lit(loc, lit),
            pattern::object::Key::BigIntLiteral((loc, lit)) => self.bigint_lit(loc, lit),
            pattern::object::Key::Computed(ck) => {
                let expr = self.convert_expr(&ck.expression);
                self.with_loc(self.f.new_computed_property_name(expr), &ck.loc)
            }
        }
    }

    fn convert_annot_or_hint(&self, ann: &types::AnnotationOrHint<Loc, Loc>) -> Option<P<Node>> {
        match ann {
            types::AnnotationOrHint::Missing(_) => None,
            types::AnnotationOrHint::Available(a) => Some(self.convert_type(&a.annotation)),
        }
    }

    fn convert_type_params_opt(
        &self,
        tparams: Option<&types::TypeParams<Loc, Loc>>,
    ) -> Option<P<NodeList>> {
        let tps = tparams?;
        let nodes: Vec<P<Node>> = tps
            .params
            .iter()
            .map(|tp| self.convert_type_param(tp))
            .collect();
        if nodes.is_empty() {
            // Empty `<>`: `tsrs` expects `pos` to point right after `<`.
            let r = self.range(&tps.loc);
            let start = r.pos().source_offset().unwrap_or(0);
            let end = r.end().source_offset().unwrap_or(start).max(start);
            if start < end {
                let inner_pos = (start + 1).min(end);
                let inner_end = end.saturating_sub(1).max(inner_pos);
                return Some(
                    self.node_list_with_range(nodes, TextRange::new(inner_pos, inner_end)),
                );
            }
            return None;
        }
        Some(self.node_list(nodes))
    }

    fn convert_type_param(&self, tp: &types::TypeParam<Loc, Loc>) -> P<Node> {
        let mut mods = Vec::new();
        if tp.const_.is_some() {
            mods.push(Kind::ConstKeyword);
        }
        if let Some(v) = &tp.variance {
            match v.kind {
                VarianceKind::Out | VarianceKind::Plus => mods.push(Kind::OutKeyword),
                VarianceKind::In | VarianceKind::Minus => mods.push(Kind::InKeyword),
                VarianceKind::InOut => {
                    mods.push(Kind::InKeyword);
                    mods.push(Kind::OutKeyword);
                }
                VarianceKind::Readonly | VarianceKind::Writeonly => {}
            }
        }
        let bound = self.convert_annot_or_hint(&tp.bound);
        let default = tp.default.as_ref().map(|d| self.convert_type(d));
        self.with_loc(
            self.f.new_type_parameter_declaration(
                self.modifiers(&mods),
                self.ident(&tp.name),
                bound,
                None,
                default,
            ),
            &tp.loc,
        )
    }

    fn convert_type_args_opt(
        &self,
        targs: Option<&types::TypeArgs<Loc, Loc>>,
    ) -> Option<P<NodeList>> {
        let tas = targs?;
        let nodes: Vec<P<Node>> = tas.arguments.iter().map(|t| self.convert_type(t)).collect();
        Some(self.node_list_with_range(nodes, self.range(&tas.loc)))
    }

    fn convert_call_type_args_opt(
        &self,
        targs: Option<&expression::CallTypeArgs<Loc, Loc>>,
    ) -> Option<P<NodeList>> {
        let tas = targs?;
        let nodes: Vec<P<Node>> = tas
            .arguments
            .iter()
            .filter_map(|a| {
                if flow_parser::ast_utils::implicit_call_type_arg_loc(self.is_ts_file, a).is_some()
                {
                    None
                } else if let expression::CallTypeArg::Explicit(t) = a {
                    Some(self.convert_type(t))
                } else {
                    None
                }
            })
            .collect();
        if nodes.is_empty() {
            None
        } else {
            Some(self.node_list_with_range(nodes, self.range(&tas.loc)))
        }
    }

    fn convert_type(&self, ty: &types::Type<Loc, Loc>) -> P<Node> {
        use types::TypeInner;
        match ty.deref() {
            TypeInner::Any { loc, .. } | TypeInner::Exists { loc, .. } => {
                self.keyword_type(Kind::AnyKeyword, loc)
            }
            TypeInner::Mixed { loc, .. } | TypeInner::Unknown { loc, .. } => {
                self.keyword_type(Kind::UnknownKeyword, loc)
            }
            TypeInner::Empty { loc, .. } | TypeInner::Never { loc, .. } => {
                self.keyword_type(Kind::NeverKeyword, loc)
            }
            TypeInner::Void { loc, .. } => self.keyword_type(Kind::VoidKeyword, loc),
            TypeInner::Undefined { loc, .. } => self.keyword_type(Kind::UndefinedKeyword, loc),
            TypeInner::Null { loc, .. } => self.with_loc(
                self.f
                    .new_literal_type_node(self.f.new_token(Kind::NullKeyword)),
                loc,
            ),
            TypeInner::Number { loc, .. } => self.keyword_type(Kind::NumberKeyword, loc),
            TypeInner::BigInt { loc, .. } => self.keyword_type(Kind::BigIntKeyword, loc),
            TypeInner::String { loc, .. } => self.keyword_type(Kind::StringKeyword, loc),
            TypeInner::Boolean { loc, .. } => self.keyword_type(Kind::BooleanKeyword, loc),
            TypeInner::Symbol { loc, .. } => self.keyword_type(Kind::SymbolKeyword, loc),
            TypeInner::UniqueSymbol { loc, .. } => self.with_loc(
                self.f.new_type_operator_node(
                    Kind::UniqueKeyword,
                    self.keyword_type(Kind::SymbolKeyword, loc),
                ),
                loc,
            ),
            TypeInner::StringLiteral { loc, literal } => self.with_loc(
                self.f.new_literal_type_node(self.string_lit(loc, literal)),
                loc,
            ),
            TypeInner::NumberLiteral { loc, literal } => {
                let expr = if literal.value < 0.0 || literal.raw.starts_with('-') {
                    let pos_raw = literal
                        .raw
                        .strip_prefix('-')
                        .unwrap_or(literal.raw.as_str());
                    let pos_lit = ast::NumberLiteral {
                        value: literal.value.abs(),
                        raw: pos_raw.into(),
                        comments: None,
                    };
                    let inner = self.number_lit(loc, &pos_lit);
                    self.f.new_prefix_unary_expression(Kind::MinusToken, inner)
                } else {
                    self.number_lit(loc, literal)
                };
                self.with_loc(self.f.new_literal_type_node(expr), loc)
            }
            TypeInner::BigIntLiteral { loc, literal } => {
                let expr = if let Some(pos_raw) = literal.raw.strip_prefix('-') {
                    let pos_lit = ast::BigIntLiteral {
                        value: literal.value.map(|v| v.abs()),
                        raw: pos_raw.into(),
                        comments: None,
                    };
                    let inner = self.bigint_lit(loc, &pos_lit);
                    self.f.new_prefix_unary_expression(Kind::MinusToken, inner)
                } else {
                    self.bigint_lit(loc, literal)
                };
                self.with_loc(self.f.new_literal_type_node(expr), loc)
            }
            TypeInner::BooleanLiteral { loc, literal } => self.with_loc(
                self.f
                    .new_literal_type_node(self.f.new_token(if literal.value {
                        Kind::TrueKeyword
                    } else {
                        Kind::FalseKeyword
                    })),
                loc,
            ),
            TypeInner::Nullable { loc, inner } => {
                let t = self.convert_type(&inner.argument);
                let null = self
                    .f
                    .new_literal_type_node(self.f.new_token(Kind::NullKeyword));
                let undef = self.keyword_type(Kind::UndefinedKeyword, loc);
                self.with_loc(
                    self.f
                        .new_union_type_node(self.node_list(vec![t, null, undef])),
                    loc,
                )
            }
            TypeInner::Array { loc, inner } => {
                let elem = self.convert_type(&inner.argument);
                self.with_loc(self.f.new_array_type_node(elem), loc)
            }
            TypeInner::Union { loc, inner } => {
                let mut types = Vec::with_capacity(inner.types.2.len() + 2);
                types.push(self.convert_type(&inner.types.0));
                types.push(self.convert_type(&inner.types.1));
                for t in &inner.types.2 {
                    types.push(self.convert_type(t));
                }
                self.with_loc(self.f.new_union_type_node(self.node_list(types)), loc)
            }
            TypeInner::Intersection { loc, inner } => {
                let mut types = Vec::with_capacity(inner.types.2.len() + 2);
                types.push(self.convert_type(&inner.types.0));
                types.push(self.convert_type(&inner.types.1));
                for t in &inner.types.2 {
                    types.push(self.convert_type(t));
                }
                self.with_loc(
                    self.f.new_intersection_type_node(self.node_list(types)),
                    loc,
                )
            }
            TypeInner::Generic { loc, inner } => {
                // Handle TS keyword types that Flow parses as Generic identifiers (e.g. `object`, `this`, `intrinsic`).
                if inner.targs.is_none() {
                    if let types::generic::Identifier::Unqualified(id) = &inner.id {
                        match id.name.as_str() {
                            "object" => return self.keyword_type(Kind::ObjectKeyword, loc),
                            "this" => return self.with_loc(self.f.new_this_type_node(), loc),
                            "intrinsic" => return self.keyword_type(Kind::IntrinsicKeyword, loc),
                            _ => {}
                        }
                    }
                }
                let targs = self.convert_type_args_opt(inner.targs.as_ref());
                if let Some((spec_loc, spec_lit, qualifier)) =
                    self.extract_import_type_generic(&inner.id)
                {
                    self.has_dynamic_import.set(true);
                    let arg = self
                        .f
                        .new_literal_type_node(self.string_lit(&spec_loc, &spec_lit));
                    return self.with_loc(
                        self.f
                            .new_import_type_node(false, arg, None, qualifier, targs),
                        loc,
                    );
                }
                let entity = self.convert_generic_ident_to_entity_name(&inner.id);
                self.with_loc(self.f.new_type_reference_node(entity, targs), loc)
            }
            TypeInner::Typeof { loc, inner } => {
                let targs = self.convert_type_args_opt(inner.targs.as_ref());
                if let Some((spec_loc, spec_lit, qualifier)) =
                    self.extract_import_type_typeof(&inner.argument)
                {
                    self.has_dynamic_import.set(true);
                    let arg = self
                        .f
                        .new_literal_type_node(self.string_lit(&spec_loc, &spec_lit));
                    return self.with_loc(
                        self.f
                            .new_import_type_node(true, arg, None, qualifier, targs),
                        loc,
                    );
                }
                let entity = self.convert_typeof_target(&inner.argument);
                self.with_loc(self.f.new_type_query_node(entity, targs), loc)
            }
            TypeInner::Keyof { loc, inner } => {
                let arg = self.convert_type(&inner.argument);
                self.with_loc(self.f.new_type_operator_node(Kind::KeyOfKeyword, arg), loc)
            }
            TypeInner::ReadOnly { loc, inner } => {
                let arg = self.convert_type(&inner.argument);
                self.with_loc(
                    self.f.new_type_operator_node(Kind::ReadonlyKeyword, arg),
                    loc,
                )
            }
            TypeInner::IndexedAccess { loc, inner } => {
                let obj = self.convert_type(&inner.object);
                let idx = self.convert_type(&inner.index);
                self.with_loc(self.f.new_indexed_access_type_node(obj, idx), loc)
            }
            TypeInner::OptionalIndexedAccess { loc, inner } => {
                let obj = self.convert_type(&inner.indexed_access.object);
                let idx = self.convert_type(&inner.indexed_access.index);
                self.with_loc(self.f.new_indexed_access_type_node(obj, idx), loc)
            }
            TypeInner::Conditional { loc, inner } => {
                let check = self.convert_type(&inner.check_type);
                let ext = self.convert_type(&inner.extends_type);
                let t = self.convert_type(&inner.true_type);
                let f = self.convert_type(&inner.false_type);
                self.with_loc(self.f.new_conditional_type_node(check, ext, t, f), loc)
            }
            TypeInner::Infer { loc, inner } => {
                let tp = self.convert_type_param(&inner.tparam);
                self.with_loc(self.f.new_infer_type_node(tp), loc)
            }
            TypeInner::Tuple { loc, inner } => {
                let elems: Vec<P<Node>> = inner
                    .elements
                    .iter()
                    .map(|el| match el {
                        types::tuple::Element::UnlabeledElement {
                            loc: eloc,
                            annot,
                            optional,
                        } => {
                            let t = self.convert_type(annot);
                            if *optional {
                                self.with_loc(self.f.new_optional_type_node(t), eloc)
                            } else {
                                t
                            }
                        }
                        types::tuple::Element::LabeledElement { loc: eloc, element } => {
                            let t = self.convert_type(&element.annot);
                            let q = element
                                .optional
                                .then(|| self.f.new_token(Kind::QuestionToken));
                            self.with_loc(
                                self.f.new_named_tuple_member(
                                    None,
                                    self.ident(&element.name),
                                    q,
                                    t,
                                ),
                                eloc,
                            )
                        }
                        types::tuple::Element::SpreadElement { loc: eloc, element } => {
                            let t = self.convert_type(&element.annot);
                            if let Some(name) = &element.name {
                                self.with_loc(
                                    self.f.new_named_tuple_member(
                                        Some(self.f.new_token(Kind::DotDotDotToken)),
                                        self.ident(name),
                                        None,
                                        t,
                                    ),
                                    eloc,
                                )
                            } else {
                                self.with_loc(self.f.new_rest_type_node(t), eloc)
                            }
                        }
                    })
                    .collect();
                self.with_loc(self.f.new_tuple_type_node(self.node_list(elems)), loc)
            }
            TypeInner::Function { loc, inner } => {
                let tparams = self.convert_type_params_opt(inner.tparams.as_ref());
                let params = self.convert_type_function_params(&inner.params);
                let ret = self.convert_type_function_return(&inner.return_);
                self.with_loc(
                    self.f.new_function_type_node(tparams, Some(params), ret),
                    loc,
                )
            }
            TypeInner::ConstructorType {
                loc,
                abstract_,
                inner,
                ..
            } => {
                let mods = if *abstract_ {
                    self.modifiers(&[Kind::AbstractKeyword])
                } else {
                    None
                };
                let tparams = self.convert_type_params_opt(inner.tparams.as_ref());
                let params = self.convert_type_function_params(&inner.params);
                let ret = self.convert_type_function_return(&inner.return_);
                self.with_loc(
                    self.f
                        .new_constructor_type_node(mods, tparams, Some(params), ret),
                    loc,
                )
            }
            TypeInner::Object { loc, inner } => {
                // Check for a single MappedType property: `{ [K in T]: V }`.
                if inner.properties.len() == 1 {
                    if let types::object::Property::MappedType(mt) = &inner.properties[0] {
                        return self.convert_mapped_type(loc, mt);
                    }
                }
                let members = self.convert_type_object_members(inner);
                self.with_loc(self.f.new_type_literal_node(members), loc)
            }
            TypeInner::Interface { loc, inner } => {
                let members = self.convert_type_object_members(&inner.body.1);
                let lit = self.with_loc(self.f.new_type_literal_node(members), loc);
                if inner.extends.is_empty() {
                    lit
                } else {
                    let mut parts: Vec<P<Node>> = inner
                        .extends
                        .iter()
                        .map(|(eloc, g)| {
                            let entity = self.convert_generic_ident_to_entity_name(&g.id);
                            let targs = self.convert_type_args_opt(g.targs.as_ref());
                            self.with_loc(self.f.new_type_reference_node(entity, targs), eloc)
                        })
                        .collect();
                    parts.push(lit);
                    self.with_loc(
                        self.f.new_intersection_type_node(self.node_list(parts)),
                        loc,
                    )
                }
            }
            TypeInner::TemplateLiteral { loc, inner } => {
                if inner.types.is_empty() {
                    let text = inner
                        .quasis
                        .first()
                        .map(|q| q.value.cooked.as_str())
                        .unwrap_or("");
                    let lit = self
                        .f
                        .new_no_substitution_template_literal(alloc_str(text), TokenFlags::None);
                    return self.with_loc(self.f.new_literal_type_node(lit), loc);
                }
                let head = match inner.quasis.first() {
                    Some(q) => self.with_loc(
                        self.f.new_template_head(
                            alloc_str(q.value.cooked.as_str()),
                            alloc_str(q.value.raw.as_str()),
                            TokenFlags::None,
                        ),
                        &q.loc,
                    ),
                    None => self.f.new_template_head("", "", TokenFlags::None),
                };
                let mut spans = Vec::with_capacity(inner.types.len());
                for (i, t) in inner.types.iter().enumerate() {
                    let ty = self.convert_type(t);
                    let lit = match inner.quasis.get(i + 1) {
                        Some(q) => {
                            let n = if i + 1 == inner.types.len() {
                                self.f.new_template_tail(
                                    alloc_str(q.value.cooked.as_str()),
                                    alloc_str(q.value.raw.as_str()),
                                    TokenFlags::None,
                                )
                            } else {
                                self.f.new_template_middle(
                                    alloc_str(q.value.cooked.as_str()),
                                    alloc_str(q.value.raw.as_str()),
                                    TokenFlags::None,
                                )
                            };
                            self.with_loc(n, &q.loc)
                        }
                        None => self.f.new_template_tail("", "", TokenFlags::None),
                    };
                    spans.push(self.f.new_template_literal_type_span(ty, lit));
                }
                self.with_loc(
                    self.f
                        .new_template_literal_type_node(head, self.node_list(spans)),
                    loc,
                )
            }
            TypeInner::Renders { inner, .. } => self.convert_type(&inner.argument),
            TypeInner::Component { loc, .. } => self.keyword_type(Kind::AnyKeyword, loc),
        }
    }

    fn convert_mapped_type(&self, loc: &Loc, mt: &types::object::MappedType<Loc, Loc>) -> P<Node> {
        let constraint = self.convert_type(&mt.source_type);
        let tp = self.with_loc(
            self.f.new_type_parameter_declaration(
                None,
                self.ident(&mt.key_tparam.name),
                Some(constraint),
                None,
                None,
            ),
            &mt.key_tparam.loc,
        );
        let name_type = mt.name_type.as_ref().map(|nt| self.convert_type(nt));
        let readonly_token = match (&mt.variance_op, &mt.variance) {
            (Some(types::object::MappedTypeVarianceOp::Add), _) => {
                Some(self.f.new_token(Kind::PlusToken))
            }
            (Some(types::object::MappedTypeVarianceOp::Remove), _) => {
                Some(self.f.new_token(Kind::MinusToken))
            }
            (None, Some(v)) if v.kind == VarianceKind::Readonly || v.kind == VarianceKind::Plus => {
                Some(self.f.new_token(Kind::ReadonlyKeyword))
            }
            _ => None,
        };
        let question_token = match mt.optional {
            types::object::MappedTypeOptionalFlag::PlusOptional => {
                Some(self.f.new_token(Kind::PlusToken))
            }
            types::object::MappedTypeOptionalFlag::MinusOptional => {
                Some(self.f.new_token(Kind::MinusToken))
            }
            types::object::MappedTypeOptionalFlag::Optional => {
                Some(self.f.new_token(Kind::QuestionToken))
            }
            types::object::MappedTypeOptionalFlag::NoOptionalFlag => None,
        };
        let prop_ty = self.convert_type(&mt.prop_type);
        self.with_loc(
            self.f.new_mapped_type_node(
                readonly_token,
                tp,
                name_type,
                question_token,
                Some(prop_ty),
                Some(self.node_list(Vec::new())),
            ),
            loc,
        )
    }

    fn convert_type_object_members(&self, obj: &types::Object<Loc, Loc>) -> P<NodeList> {
        let mut members = Vec::new();
        for prop in obj.properties.iter() {
            match prop {
                types::object::Property::NormalProperty(np) => {
                    let mut mod_nodes = Vec::new();
                    if np.variance.as_ref().is_some_and(|v| {
                        v.kind == VarianceKind::Readonly || v.kind == VarianceKind::Plus
                    }) {
                        mod_nodes.push(self.f.new_modifier(Kind::ReadonlyKeyword));
                    }
                    let has_mods = !mod_nodes.is_empty();
                    let mods = self.modifiers_with_nodes(mod_nodes);
                    let name = self.convert_object_key(&np.key);
                    let q = np.optional.then(|| self.f.new_token(Kind::QuestionToken));
                    match &np.value {
                        types::object::PropertyValue::Init(ty_opt) => {
                            if np.method {
                                if let Some(ty) = ty_opt {
                                    if let types::TypeInner::Function { inner, .. } = ty.deref() {
                                        let tparams =
                                            self.convert_type_params_opt(inner.tparams.as_ref());
                                        let params =
                                            self.convert_type_function_params(&inner.params);
                                        let ret = self.convert_type_function_return(&inner.return_);
                                        let is_construct_sig = !np.optional
                                            && !has_mods
                                            && matches!(
                                                &np.key,
                                                expression::object::Key::Identifier(id)
                                                    if id.name == "new"
                                            );
                                        if is_construct_sig {
                                            members.push(self.with_loc(
                                                self.f.new_construct_signature_declaration(
                                                    tparams,
                                                    Some(params),
                                                    ret,
                                                ),
                                                &np.loc,
                                            ));
                                        } else {
                                            members.push(self.with_loc(
                                                self.f.new_method_signature_declaration(
                                                    mods,
                                                    name,
                                                    q,
                                                    tparams,
                                                    Some(params),
                                                    ret,
                                                ),
                                                &np.loc,
                                            ));
                                        }
                                        continue;
                                    }
                                }
                            }
                            let ty = ty_opt.as_ref().map(|t| self.convert_type(t));
                            members.push(
                                self.with_loc(
                                    self.f.new_property_signature_declaration(
                                        mods, name, q, ty, None,
                                    ),
                                    &np.loc,
                                ),
                            );
                        }
                        types::object::PropertyValue::Get(_, fn_ty) => {
                            let tparams = self.convert_type_params_opt(fn_ty.tparams.as_ref());
                            let params = self.convert_type_function_params(&fn_ty.params);
                            let ret = self.convert_type_function_return(&fn_ty.return_);
                            members.push(self.with_loc(
                                self.f.new_get_accessor_declaration(
                                    mods,
                                    name,
                                    tparams,
                                    Some(params),
                                    ret,
                                    None,
                                    None,
                                ),
                                &np.loc,
                            ));
                        }
                        types::object::PropertyValue::Set(_, fn_ty) => {
                            let tparams = self.convert_type_params_opt(fn_ty.tparams.as_ref());
                            let params = self.convert_type_function_params(&fn_ty.params);
                            let ret = self.convert_type_function_return(&fn_ty.return_);
                            members.push(self.with_loc(
                                self.f.new_set_accessor_declaration(
                                    mods,
                                    name,
                                    tparams,
                                    Some(params),
                                    ret,
                                    None,
                                    None,
                                ),
                                &np.loc,
                            ));
                        }
                    }
                }
                types::object::Property::Indexer(idx) => {
                    members.push(self.convert_type_indexer(idx));
                }
                types::object::Property::CallProperty(cp) => {
                    let fn_ty = &cp.value.1;
                    let tparams = self.convert_type_params_opt(fn_ty.tparams.as_ref());
                    let params = self.convert_type_function_params(&fn_ty.params);
                    let ret = self.convert_type_function_return(&fn_ty.return_);
                    // Check source text for `new` construct signature vs plain call signature.
                    let is_construct = self
                        .range(&cp.loc)
                        .pos()
                        .source_offset()
                        .and_then(|p| self.source_text.get(p as usize..))
                        .is_some_and(|s| {
                            s.starts_with("new")
                                && s.as_bytes()
                                    .get(3)
                                    .is_some_and(|&b| !b.is_ascii_alphanumeric() && b != b'_')
                        });
                    let node = if is_construct {
                        self.f
                            .new_construct_signature_declaration(tparams, Some(params), ret)
                    } else {
                        self.f
                            .new_call_signature_declaration(tparams, Some(params), ret)
                    };
                    members.push(self.with_loc(node, &cp.loc));
                }
                types::object::Property::SpreadProperty(_)
                | types::object::Property::InternalSlot(_)
                | types::object::Property::MappedType(_)
                | types::object::Property::PrivateField(_) => {}
            }
        }
        self.node_list(members)
    }

    fn convert_type_indexer(&self, idx: &types::object::Indexer<Loc, Loc>) -> P<Node> {
        let mut mods = Vec::new();
        if idx.static_ {
            mods.push(Kind::StaticKeyword);
        }
        if idx
            .variance
            .as_ref()
            .is_some_and(|v| v.kind == VarianceKind::Readonly || v.kind == VarianceKind::Plus)
        {
            mods.push(Kind::ReadonlyKeyword);
        }
        let pname = idx
            .id
            .as_ref()
            .map(|id| self.ident(id))
            .unwrap_or_else(|| self.ident_str("key", &idx.loc));
        let key_ty = self.convert_type(&idx.key);
        let val_ty = self.convert_type(&idx.value);
        let param = self
            .f
            .new_parameter_declaration(None, None, pname, None, Some(key_ty), None);
        self.with_loc(
            self.f.new_index_signature_declaration(
                self.modifiers(&mods),
                Some(self.node_list(vec![param])),
                Some(val_ty),
            ),
            &idx.loc,
        )
    }

    fn convert_type_function_params(
        &self,
        params: &types::function::Params<Loc, Loc>,
    ) -> P<NodeList> {
        let mut nodes = Vec::new();
        if let Some(this_p) = &params.this {
            let ty = self.convert_type(&this_p.annot.annotation);
            nodes.push(self.with_loc(
                self.f.new_parameter_declaration(
                    None,
                    None,
                    self.ident_str("this", &this_p.loc),
                    None,
                    Some(ty),
                    None,
                ),
                &this_p.loc,
            ));
        }
        for (idx, p) in params.params.iter().enumerate() {
            let node = match &p.param {
                types::function::ParamKind::Anonymous(t) => {
                    // In TypeScript, a bare identifier in a function/method signature parameter
                    // list without `:` (e.g. `interface I { f(a, b): void; }`) is an untyped
                    // parameter NAME, not an anonymous type annotation!
                    if let Some(param_name) = self.bare_ts_param_name(t) {
                        self.f.new_parameter_declaration(
                            None,
                            None,
                            self.ident_str(param_name, t.loc()),
                            None,
                            None,
                            None,
                        )
                    } else {
                        let ty = self.convert_type(t);
                        self.f.new_parameter_declaration(
                            None,
                            None,
                            self.ident_str(&format!("arg{idx}"), &p.loc),
                            None,
                            Some(ty),
                            None,
                        )
                    }
                }
                types::function::ParamKind::Labeled {
                    name,
                    annot,
                    optional,
                } => {
                    let is_omitted_annot = matches!(
                        annot.deref(),
                        types::TypeInner::Any { loc, .. } if loc.start == loc.end
                    );
                    let ty = (!is_omitted_annot).then(|| self.convert_type(annot));
                    let q = optional.then(|| self.f.new_token(Kind::QuestionToken));
                    self.f
                        .new_parameter_declaration(None, None, self.ident(name), q, ty, None)
                }
                types::function::ParamKind::Destructuring(pat) => {
                    let (name, ty, opt) = self.convert_pattern_to_binding_and_type(pat);
                    let q = opt.then(|| self.f.new_token(Kind::QuestionToken));
                    self.f
                        .new_parameter_declaration(None, None, name, q, ty, None)
                }
            };
            nodes.push(self.with_loc(node, &p.loc));
        }
        if let Some(rest) = &params.rest {
            let (name, ty) = match &rest.argument.param {
                types::function::ParamKind::Anonymous(t) => {
                    if let Some(param_name) = self.bare_ts_param_name(t) {
                        (self.ident_str(param_name, t.loc()), None)
                    } else {
                        (
                            self.ident_str("args", &rest.loc),
                            Some(self.convert_type(t)),
                        )
                    }
                }
                types::function::ParamKind::Labeled { name, annot, .. } => {
                    let is_omitted = matches!(
                        annot.deref(),
                        types::TypeInner::Any { loc, .. } if loc.start == loc.end
                    );
                    (
                        self.ident(name),
                        (!is_omitted).then(|| self.convert_type(annot)),
                    )
                }
                types::function::ParamKind::Destructuring(pat) => {
                    let (n, t, _) = self.convert_pattern_to_binding_and_type(pat);
                    (n, t)
                }
            };
            nodes.push(self.with_loc(
                self.f.new_parameter_declaration(
                    None,
                    Some(self.f.new_token(Kind::DotDotDotToken)),
                    name,
                    None,
                    ty,
                    None,
                ),
                &rest.loc,
            ));
        }
        self.node_list_with_range(nodes, self.range(&params.loc))
    }

    fn convert_type_function_return(
        &self,
        ret: &types::function::ReturnAnnotation<Loc, Loc>,
    ) -> Option<P<Node>> {
        match ret {
            types::function::ReturnAnnotation::Missing(_) => None,
            types::function::ReturnAnnotation::Available(ann) => {
                if matches!(
                    ann.annotation.deref(),
                    types::TypeInner::Any { loc, .. } if loc.start == loc.end
                ) {
                    None
                } else {
                    Some(self.convert_type(&ann.annotation))
                }
            }
            types::function::ReturnAnnotation::TypeGuard(tg) => Some(self.convert_type_guard(tg)),
        }
    }

    fn convert_generic_ident_to_entity_name(
        &self,
        gid: &types::generic::Identifier<Loc, Loc>,
    ) -> P<Node> {
        match gid {
            types::generic::Identifier::Unqualified(id) => self.ident(id),
            types::generic::Identifier::Qualified(q) => {
                let left = self.convert_generic_ident_to_entity_name(&q.qualification);
                self.with_loc(self.f.new_qualified_name(left, self.ident(&q.id)), &q.loc)
            }
            types::generic::Identifier::ImportTypeAnnot(it) => self.ident_str("any", &it.loc),
        }
    }

    fn convert_generic_ident_to_expr(&self, gid: &types::generic::Identifier<Loc, Loc>) -> P<Node> {
        match gid {
            types::generic::Identifier::Unqualified(id) => self.ident(id),
            types::generic::Identifier::Qualified(q) => {
                let left = self.convert_generic_ident_to_expr(&q.qualification);
                self.with_loc(
                    self.f.new_property_access_expression(
                        left,
                        None,
                        self.ident(&q.id),
                        NodeFlags::None,
                    ),
                    &q.loc,
                )
            }
            types::generic::Identifier::ImportTypeAnnot(it) => self.ident_str("Object", &it.loc),
        }
    }

    fn extract_import_type_generic(
        &self,
        gid: &types::generic::Identifier<Loc, Loc>,
    ) -> Option<(Loc, ast::StringLiteral<Loc>, Option<P<Node>>)> {
        match gid {
            types::generic::Identifier::ImportTypeAnnot(it) => {
                Some((it.source.0.clone(), it.source.1.clone(), None))
            }
            types::generic::Identifier::Qualified(q) => {
                let (sloc, slit, left) = self.extract_import_type_generic(&q.qualification)?;
                let right = self.ident(&q.id);
                let qual = match left {
                    None => right,
                    Some(l) => self.with_loc(self.f.new_qualified_name(l, right), &q.loc),
                };
                Some((sloc, slit, Some(qual)))
            }
            types::generic::Identifier::Unqualified(_) => None,
        }
    }

    fn extract_import_type_typeof(
        &self,
        target: &types::typeof_::Target<Loc, Loc>,
    ) -> Option<(Loc, ast::StringLiteral<Loc>, Option<P<Node>>)> {
        match target {
            types::typeof_::Target::Import(it) => {
                Some((it.source.0.clone(), it.source.1.clone(), None))
            }
            types::typeof_::Target::Qualified(q) => {
                let (sloc, slit, left) = self.extract_import_type_typeof(&q.qualification)?;
                let right = self.ident(&q.id);
                let qual = match left {
                    None => right,
                    Some(l) => self.with_loc(self.f.new_qualified_name(l, right), &q.loc),
                };
                Some((sloc, slit, Some(qual)))
            }
            types::typeof_::Target::Unqualified(_) => None,
        }
    }

    fn convert_typeof_target(&self, target: &types::typeof_::Target<Loc, Loc>) -> P<Node> {
        match target {
            types::typeof_::Target::Unqualified(id) => self.ident(id),
            types::typeof_::Target::Qualified(q) => {
                let left = self.convert_typeof_target(&q.qualification);
                self.with_loc(self.f.new_qualified_name(left, self.ident(&q.id)), &q.loc)
            }
            types::typeof_::Target::Import(it) => self.ident_str("any", &it.loc),
        }
    }

    fn bare_ts_param_name<'t>(&self, t: &'t types::Type<Loc, Loc>) -> Option<&'t str> {
        match t.deref() {
            types::TypeInner::Generic { inner, .. }
                if inner.targs.is_none()
                    && let types::generic::Identifier::Unqualified(id) = &inner.id =>
            {
                Some(id.name.as_str())
            }
            types::TypeInner::Any { .. } => Some("any"),
            types::TypeInner::Mixed { .. } => Some("mixed"),
            types::TypeInner::Unknown { .. } => Some("unknown"),
            types::TypeInner::Never { .. } => Some("never"),
            types::TypeInner::Void { .. } => Some("void"),
            types::TypeInner::Undefined { .. } => Some("undefined"),
            types::TypeInner::Null { .. } => Some("null"),
            types::TypeInner::Number { .. } => Some("number"),
            types::TypeInner::BigInt { .. } => Some("bigint"),
            types::TypeInner::String { .. } => Some("string"),
            types::TypeInner::Boolean { .. } => Some("boolean"),
            types::TypeInner::Symbol { .. } => Some("symbol"),
            _ => None,
        }
    }

    fn push_ts_accessibility_mod(
        &self,
        acc: &Option<class::ts_accessibility::TSAccessibility<Loc>>,
        out: &mut Vec<P<Node>>,
    ) {
        if let Some(a) = acc {
            let k = match a.kind {
                class::ts_accessibility::Kind::Public => Kind::PublicKeyword,
                class::ts_accessibility::Kind::Protected => Kind::ProtectedKeyword,
                class::ts_accessibility::Kind::Private => Kind::PrivateKeyword,
            };
            out.push(self.with_loc(self.f.new_modifier(k), &a.loc));
        }
    }
}

fn is_trivia_only(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c => i += 1,
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                if i + 1 < bytes.len() {
                    i += 2;
                } else {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}
