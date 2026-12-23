/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Compact integer ABI for parser options across the WASM boundary.

use std::path::Path;

use flow_oxc_parser::FlowCommentSyntaxMode;
use flow_oxc_span::SourceType;

pub const FLAG_PRESERVE_PARENS: u32 = 1 << 0;
pub const FLAG_ALLOW_RETURN_OUTSIDE_FUNCTION: u32 = 1 << 1;
pub const FLAG_TOKENS: u32 = 1 << 2;
pub const FLAG_CODEFRAMES: u32 = 1 << 3;
pub const FLAG_AST_TYPE_JS: u32 = 1 << 4;
pub const FLAG_AST_TYPE_TS: u32 = 1 << 5;
pub const FLAG_BABEL_LOWER: u32 = 1 << 6;
pub const FLAG_REACT_19: u32 = 1 << 7;
pub const FLAG_LOWER_ENUMS: u32 = 1 << 8;
pub const FLAG_CUSTOM_ENUM_RUNTIME: u32 = 1 << 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LangOption {
    Auto,
    Js,
    Jsx,
    Ts,
    Tsx,
    Dts,
    Flow,
}

impl LangOption {
    pub fn from_code(code: u32) -> Self {
        match code & 0xF {
            1 => Self::Js,
            2 => Self::Jsx,
            3 => Self::Ts,
            4 => Self::Tsx,
            5 => Self::Dts,
            6 => Self::Flow,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceTypeOption {
    Auto,
    Script,
    Module,
    CommonJs,
    Unambiguous,
}

impl SourceTypeOption {
    pub fn from_code(code: u32) -> Self {
        match code & 0xF {
            1 => Self::Script,
            2 => Self::Module,
            3 => Self::CommonJs,
            4 => Self::Unambiguous,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowModeOption {
    Auto,
    All,
    Detect,
    RequirePragma,
}

impl FlowModeOption {
    pub fn from_code(code: u32) -> Self {
        match code & 0xF {
            1 => Self::All,
            2 => Self::Detect,
            3 => Self::RequirePragma,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AstTypeOption {
    Auto,
    Js,
    Ts,
}

#[derive(Debug, Clone, Copy)]
pub struct WasmParseOptions {
    pub preserve_parens: bool,
    pub allow_return_outside_function: bool,
    pub tokens: bool,
    pub codeframes: bool,
    pub babel_lower: bool,
    pub react_19: bool,
    pub lower_enums: bool,
    pub custom_enum_runtime: bool,
    pub ast_type: AstTypeOption,
    pub lang: LangOption,
    pub source_type: SourceTypeOption,
    pub flow_mode: FlowModeOption,
    pub flow_comment_syntax: FlowCommentSyntaxMode,
}

impl WasmParseOptions {
    pub fn from_abi(flags: u32, lang_and_mode: u32) -> Self {
        let ast_type = if (flags & FLAG_AST_TYPE_TS) != 0 {
            AstTypeOption::Ts
        } else if (flags & FLAG_AST_TYPE_JS) != 0 {
            AstTypeOption::Js
        } else {
            AstTypeOption::Auto
        };

        let flow_comment_syntax = match (lang_and_mode >> 12) & 0xF {
            1 => FlowCommentSyntaxMode::Recognize,
            2 => FlowCommentSyntaxMode::IgnoreFileWithFormatDirective,
            3 => FlowCommentSyntaxMode::RecognizeOnlyForFileWithNoformat,
            _ => FlowCommentSyntaxMode::IgnoreAll,
        };

        Self {
            preserve_parens: (flags & FLAG_PRESERVE_PARENS) != 0,
            allow_return_outside_function: (flags & FLAG_ALLOW_RETURN_OUTSIDE_FUNCTION) != 0,
            tokens: (flags & FLAG_TOKENS) != 0,
            codeframes: (flags & FLAG_CODEFRAMES) != 0,
            babel_lower: (flags & FLAG_BABEL_LOWER) != 0,
            react_19: (flags & FLAG_REACT_19) != 0,
            lower_enums: (flags & FLAG_LOWER_ENUMS) != 0,
            custom_enum_runtime: (flags & FLAG_CUSTOM_ENUM_RUNTIME) != 0,
            ast_type,
            lang: LangOption::from_code(lang_and_mode),
            source_type: SourceTypeOption::from_code(lang_and_mode >> 4),
            flow_mode: FlowModeOption::from_code(lang_and_mode >> 8),
            flow_comment_syntax,
        }
    }

    pub fn resolve_source_type(&self, filename: &str) -> SourceType {
        let mut ty = match self.lang {
            LangOption::Js => SourceType::unambiguous(),
            LangOption::Jsx => SourceType::unambiguous().with_jsx(true),
            LangOption::Ts => SourceType::ts(),
            LangOption::Tsx => SourceType::tsx(),
            LangOption::Dts => SourceType::d_ts(),
            LangOption::Flow => SourceType::unambiguous().with_flow(true).with_jsx(true),
            LangOption::Auto => source_type_from_filename(filename),
        };

        // `flow: 'all'` forces Flow for JS/JSX/auto inputs (explicit TS/TSX/DTS stay TypeScript).
        // `Detect` and `RequirePragma` delegate to `flow_oxc_parser`'s `@flow` pragma detection.
        if self.flow_mode == FlowModeOption::All && !ty.is_typescript() {
            ty = ty.with_flow(true).with_jsx(true);
        }

        match self.source_type {
            SourceTypeOption::Script => ty.with_script(true),
            SourceTypeOption::Module => ty.with_module(true),
            SourceTypeOption::CommonJs => ty.with_commonjs(true),
            SourceTypeOption::Unambiguous => ty.with_unambiguous(true),
            SourceTypeOption::Auto => ty,
        }
    }

    pub fn is_ts_ast(&self, final_source_type: SourceType, is_flow_language: bool) -> bool {
        match self.ast_type {
            AstTypeOption::Js => false,
            AstTypeOption::Ts => true,
            AstTypeOption::Auto => final_source_type.is_typescript() || is_flow_language,
        }
    }
}

fn source_type_from_filename(filename: &str) -> SourceType {
    if filename.is_empty() {
        return SourceType::unambiguous().with_jsx(true);
    }
    if filename.ends_with(".flow") {
        let base = if filename.ends_with(".mjs.flow") {
            SourceType::mjs()
        } else if filename.ends_with(".cjs.flow") {
            SourceType::cjs()
        } else {
            SourceType::unambiguous()
        };
        return base.with_flow(true).with_jsx(true);
    }
    match SourceType::from_path(Path::new(filename)) {
        Ok(st) => {
            if st.is_javascript() {
                st.with_jsx(true)
            } else {
                st
            }
        }
        Err(_) => SourceType::unambiguous().with_jsx(true),
    }
}
