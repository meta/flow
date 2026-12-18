/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use dupe::Dupe;
use flow_data_structure_wrapper::smol_str::FlowSmolStr;

use crate::ast::CommentKind;
use crate::ast::Program;
use crate::ast::statement::StatementInner;
use crate::file_key::FileKey;
use crate::file_key::has_dts_ext;
use crate::loc::Loc;

/// A TypeScript triple-slash reference directive (`/// <reference path="..." />` or
/// `/// <reference types="..." />`) from the leading comments of a file.
#[derive(
    Clone,
    Debug,
    Dupe,
    Eq,
    Hash,
    Ord,
    PartialEq,
    PartialOrd,
    serde::Deserialize,
    serde::Serialize
)]
pub enum TsReferenceDirective {
    Path(FlowSmolStr),
    Types(FlowSmolStr),
}

fn parse_triple_slash_reference(comment_text: &str) -> Option<TsReferenceDirective> {
    let rest = comment_text.strip_prefix('/')?.trim_start();
    const TAG: &[u8] = b"<reference";
    if !rest
        .as_bytes()
        .get(..TAG.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(TAG))
    {
        return None;
    }
    let after_tag = &rest[TAG.len()..];
    if !after_tag.starts_with(|c: char| c.is_ascii_whitespace()) {
        return None;
    }
    let bytes = after_tag.as_bytes();
    let mut has_no_default_lib = false;
    let mut has_lib = false;
    let mut types_val: Option<&str> = None;
    let mut path_val: Option<&str> = None;
    let mut saw_close = false;
    let mut pos = 0;
    while pos < bytes.len() {
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if bytes[pos..].starts_with(b"/>") {
            saw_close = true;
            break;
        }
        let name_start = pos;
        while pos < after_tag.len()
            && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'-' || bytes[pos] == b'_')
        {
            pos += 1;
        }
        if pos == name_start {
            return None;
        }
        let attr_name = &after_tag[name_start..pos];
        while pos < after_tag.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= after_tag.len() || bytes[pos] != b'=' {
            return None;
        }
        pos += 1;
        while pos < after_tag.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= after_tag.len() || (bytes[pos] != b'"' && bytes[pos] != b'\'') {
            return None;
        }
        let quote = bytes[pos];
        pos += 1;
        let val_start = pos;
        while pos < after_tag.len() && bytes[pos] != quote {
            pos += 1;
        }
        if pos >= after_tag.len() {
            return None;
        }
        let val = &after_tag[val_start..pos];
        pos += 1;
        if attr_name.eq_ignore_ascii_case("no-default-lib") {
            has_no_default_lib = true;
        } else if attr_name.eq_ignore_ascii_case("types") {
            types_val = Some(val);
        } else if attr_name.eq_ignore_ascii_case("lib") {
            has_lib = true;
        } else if attr_name.eq_ignore_ascii_case("path") {
            path_val = Some(val);
        }
    }
    if !saw_close || has_no_default_lib {
        return None;
    }
    if let Some(t) = types_val {
        return (!t.is_empty()).then(|| TsReferenceDirective::Types(FlowSmolStr::new(t)));
    }
    if has_lib {
        return None;
    }
    path_val
        .filter(|p| !p.is_empty())
        .map(|p| TsReferenceDirective::Path(FlowSmolStr::new(p)))
}

/// Extracts TypeScript triple-slash `path` and `types` reference directives from comments
/// preceding the first statement of `ast`, matching TypeScript's leading-trivia rule.
pub fn extract_ts_reference_directives(ast: &Program<Loc, Loc>) -> Vec<TsReferenceDirective> {
    let first_stmt_loc = ast.statements.first().map(|stmt| stmt.loc());
    let mut directives = Vec::new();
    for comment in ast.all_comments.iter() {
        if first_stmt_loc.is_some_and(|loc| comment.loc >= *loc) {
            break;
        }
        if comment.kind == CommentKind::Line
            && let Some(directive) = parse_triple_slash_reference(&comment.text)
            && !directives.contains(&directive)
        {
            directives.push(directive);
        }
    }
    directives
}

#[derive(
    Copy,
    Clone,
    Debug,
    Dupe,
    Eq,
    Hash,
    Ord,
    PartialEq,
    PartialOrd,
    serde::Deserialize,
    serde::Serialize
)]
pub enum DtsFileKind {
    ExternalModule,
    GlobalLibdef,
    Invalid,
}

#[derive(Copy, Clone, Debug, Dupe, Eq, PartialEq)]
pub enum FileSemanticRole {
    SourceModule,
    GlobalLibdef,
}

impl FileSemanticRole {
    pub fn from_physical_key(file: &FileKey) -> Self {
        if file.is_lib_file() {
            Self::GlobalLibdef
        } else {
            Self::SourceModule
        }
    }

    pub fn from_dts_file_kind(file: &FileKey, kind: Option<DtsFileKind>) -> Self {
        if file.is_lib_file() || kind == Some(DtsFileKind::GlobalLibdef) {
            Self::GlobalLibdef
        } else {
            Self::SourceModule
        }
    }

    pub fn is_global_libdef(self) -> bool {
        self == Self::GlobalLibdef
    }
}

pub fn invalid_dts_file_kind(file: &FileKey) -> Option<DtsFileKind> {
    has_dts_ext(file.as_str()).then_some(DtsFileKind::Invalid)
}

pub fn dts_file_kind(file: &FileKey, ast: &Program<Loc, Loc>) -> Option<DtsFileKind> {
    let filename = file.as_str();
    if !has_dts_ext(filename) {
        None
    } else if is_external_module(ast) {
        Some(DtsFileKind::ExternalModule)
    } else {
        Some(DtsFileKind::GlobalLibdef)
    }
}

pub fn is_external_module<Loc: Dupe>(ast: &Program<Loc, Loc>) -> bool {
    ast.statements
        .iter()
        .any(|statement| is_external_module_statement(statement))
}

pub fn has_top_level_declare_global<Loc: Dupe>(ast: &Program<Loc, Loc>) -> bool {
    ast.statements.iter().any(|statement| {
        matches!(
            &**statement,
            StatementInner::DeclareNamespace { inner, .. }
                if matches!(inner.id, crate::ast::statement::declare_namespace::Id::Global(_))
        )
    })
}

pub fn has_top_level_module_augmentation<Loc: Dupe>(ast: &Program<Loc, Loc>) -> bool {
    ast.statements.iter().any(|statement| {
        matches!(
            &**statement,
            StatementInner::DeclareModule { inner, .. }
                if matches!(inner.id, crate::ast::statement::declare_module::Id::Literal(_))
        )
    })
}

pub fn has_top_level_namespace_export<Loc: Dupe>(ast: &Program<Loc, Loc>) -> bool {
    ast.statements.iter().any(|statement| {
        matches!(
            &**statement,
            StatementInner::NamespaceExportDeclaration { .. }
        )
    })
}

fn is_external_module_statement<Loc: Dupe>(statement: &StatementInner<Loc, Loc>) -> bool {
    match statement {
        StatementInner::ImportDeclaration { .. }
        | StatementInner::ExportNamedDeclaration { .. }
        | StatementInner::ExportDefaultDeclaration { .. }
        | StatementInner::ExportAssignment { .. }
        | StatementInner::DeclareExportDeclaration { .. } => true,
        StatementInner::ImportEqualsDeclaration { inner, .. } => {
            inner.is_export
                || matches!(
                    inner.module_reference,
                    crate::ast::statement::import_equals_declaration::ModuleReference::ExternalModuleReference(..)
                )
        }
        StatementInner::Block { .. }
        | StatementInner::Break { .. }
        | StatementInner::ClassDeclaration { .. }
        | StatementInner::ComponentDeclaration { .. }
        | StatementInner::Continue { .. }
        | StatementInner::Debugger { .. }
        | StatementInner::DeclareClass { .. }
        | StatementInner::DeclareComponent { .. }
        | StatementInner::DeclareEnum { .. }
        | StatementInner::DeclareFunction { .. }
        | StatementInner::DeclareInterface { .. }
        | StatementInner::DeclareModule { .. }
        | StatementInner::DeclareModuleExports { .. }
        | StatementInner::DeclareNamespace { .. }
        | StatementInner::DeclareTypeAlias { .. }
        | StatementInner::DeclareOpaqueType { .. }
        | StatementInner::DeclareVariable { .. }
        | StatementInner::DoWhile { .. }
        | StatementInner::Empty { .. }
        | StatementInner::EnumDeclaration { .. }
        | StatementInner::Expression { .. }
        | StatementInner::For { .. }
        | StatementInner::ForIn { .. }
        | StatementInner::ForOf { .. }
        | StatementInner::FunctionDeclaration { .. }
        | StatementInner::If { .. }
        | StatementInner::InterfaceDeclaration { .. }
        | StatementInner::Labeled { .. }
        | StatementInner::Match { .. }
        | StatementInner::NamespaceExportDeclaration { .. }
        | StatementInner::RecordDeclaration { .. }
        | StatementInner::Return { .. }
        | StatementInner::Switch { .. }
        | StatementInner::Throw { .. }
        | StatementInner::Try { .. }
        | StatementInner::TypeAlias { .. }
        | StatementInner::OpaqueType { .. }
        | StatementInner::VariableDeclaration { .. }
        | StatementInner::While { .. }
        | StatementInner::With { .. } => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PERMISSIVE_PARSE_OPTIONS;
    use crate::parse_program_without_file;

    fn extract(source: &str) -> Vec<TsReferenceDirective> {
        let (ast, _) =
            parse_program_without_file(false, None, Some(PERMISSIVE_PARSE_OPTIONS), Ok(source));
        extract_ts_reference_directives(&ast)
    }

    #[test]
    fn extracts_types_and_path_directives_from_leading_comments() {
        let source = r#"// header comment
/// <reference types="node" />
///<reference types='vite/client'/>
/// <reference types="node" resolution-mode="require" />
/// <reference resolution-mode="import" types="@webgpu/types" />
/// <reference path="globals.d.ts" />
/// <reference path="./inspector.d.ts" /> // trailing comment
/// <reference lib="es2022" />
/// <reference no-default-lib="true" />
//// <reference types="four-slashes-ignored" />
// <reference types="two-slashes-ignored" />
/* / <reference types="block-ignored" /> */
export const x = 1;
/// <reference types="after-statement-ignored" />
"#;
        assert_eq!(
            extract(source),
            vec![
                TsReferenceDirective::Types(FlowSmolStr::new("node")),
                TsReferenceDirective::Types(FlowSmolStr::new("vite/client")),
                TsReferenceDirective::Types(FlowSmolStr::new("@webgpu/types")),
                TsReferenceDirective::Path(FlowSmolStr::new("globals.d.ts")),
                TsReferenceDirective::Path(FlowSmolStr::new("./inspector.d.ts")),
            ]
        );
    }

    #[test]
    fn extracts_from_comment_only_file() {
        let source = "/// <reference types=\"babel__core\" />\n/// <reference types=\"node\" />\n";
        assert_eq!(
            extract(source),
            vec![
                TsReferenceDirective::Types(FlowSmolStr::new("babel__core")),
                TsReferenceDirective::Types(FlowSmolStr::new("node")),
            ]
        );
    }

    #[test]
    fn ignores_empty_and_malformed_directives() {
        let source = "/// <reference types=\"\" />\n/// <reference path=\"\" />\n/// <reference types=\"unterminated />\n";
        assert!(extract(source).is_empty());
    }

    #[test]
    fn handles_non_ascii_triple_slash_comments_without_panicking() {
        let source =
            "/// 日本語の説明\n/// <reference €\n/// <reference types=\"node\" /> // 日本語\n";
        assert_eq!(
            extract(source),
            vec![TsReferenceDirective::Types(FlowSmolStr::new("node"))]
        );
    }
}
