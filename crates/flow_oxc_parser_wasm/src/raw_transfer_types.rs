/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Arena-allocated raw-transfer types laid out directly in WASM linear memory.
//!
//! All structs here are `#[repr(C)]` with layouts verified at compile time on
//! 32-bit targets by `generated::assert_layouts`. JS reads them straight out of
//! `WebAssembly.Memory.buffer` with zero intermediate serialization.

use std::sync::Arc;

use flow_oxc_allocator::Allocator;
use flow_oxc_allocator::ArenaVec;
use flow_oxc_allocator::FromIn;
use flow_oxc_ast::ast::Comment;
use flow_oxc_ast::ast::Program;
use flow_oxc_diagnostics::LabeledSpan;
use flow_oxc_diagnostics::NamedSource;
use flow_oxc_diagnostics::OxcDiagnostic;
use flow_oxc_diagnostics::Severity;
use flow_oxc_parser::Kind;
use flow_oxc_parser::Token;
use flow_oxc_span::Span;
use flow_oxc_str::Str;
use flow_oxc_syntax::module_record::DynamicImport;
use flow_oxc_syntax::module_record::ExportEntry;
use flow_oxc_syntax::module_record::ImportEntry;
use flow_oxc_syntax::module_record::ModuleRecord;
use flow_oxc_syntax::module_record::NameSpan;
use rustc_hash::FxHashMap;

/// Fixed-layout metadata header returned by `parse_raw`.
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct RawTransferMetadata {
    /// Byte offset of `RawTransferData` in WASM linear memory (0 on invalid UTF-8).
    pub data_offset: u32,
    /// Byte offset of the UTF-8 source buffer in WASM linear memory.
    pub source_offset: u32,
    /// Byte length of the UTF-8 source buffer.
    pub source_len: u32,
    /// Byte offset of the `SerializedToken` array in WASM linear memory (0 if omitted).
    pub tokens_offset: u32,
    /// Number of `SerializedToken` elements.
    pub tokens_len: u32,
    /// 1 if the AST includes TS/Flow fields, 0 for pure JS ESTree.
    pub is_ts: u8,
    /// 1 if parsed in the Flow dialect.
    pub is_flow: u8,
    /// 1 if parsing aborted with an unrecoverable fatal error.
    pub fatal_error: u8,
    /// 1 if the source contains any non-ASCII byte.
    pub has_non_ascii: u8,
    /// Byte offset of `Span` array for lowered component `FunctionDeclaration`s (0 if empty).
    pub component_spans_offset: u32,
    /// Number of lowered component spans.
    pub component_spans_len: u32,
    /// Byte offset of `Span` array for lowered hook `FunctionDeclaration`s (0 if empty).
    pub hook_spans_offset: u32,
    /// Number of lowered hook spans.
    pub hook_spans_len: u32,
}

/// Top-level payload allocated inside the parser's arena.
#[repr(C)]
pub struct RawTransferData<'a> {
    pub program: Program<'a>,
    pub comments: ArenaVec<'a, Comment>,
    pub module: EcmaScriptModule<'a>,
    pub errors: ArenaVec<'a, RawError<'a>>,
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawErrorSeverity {
    Error = 0,
    Warning = 1,
    Advice = 2,
}

impl From<Severity> for RawErrorSeverity {
    fn from(value: Severity) -> Self {
        match value {
            Severity::Error => Self::Error,
            Severity::Warning => Self::Warning,
            Severity::Advice => Self::Advice,
        }
    }
}

#[repr(C)]
pub struct RawErrorLabel<'a> {
    pub span: Span,
    pub message: Option<Str<'a>>,
}

impl<'a> FromIn<'a, &LabeledSpan> for RawErrorLabel<'a> {
    fn from_in(label: &LabeledSpan, allocator: &'a Allocator) -> Self {
        Self {
            span: Span::sized(label.offset(), label.len()),
            message: label
                .label()
                .map(|message| Str::from_str_in(message, &allocator)),
        }
    }
}

#[repr(C)]
pub struct RawError<'a> {
    pub message: Str<'a>,
    pub help_message: Option<Str<'a>>,
    pub codeframe: Option<Str<'a>>,
    pub labels: ArenaVec<'a, RawErrorLabel<'a>>,
    pub severity: RawErrorSeverity,
}

impl<'a> RawError<'a> {
    pub fn from_lowering_error_in(span: Span, message: &str, allocator: &'a Allocator) -> Self {
        let labels = ArenaVec::from_array_in(
            [RawErrorLabel {
                span,
                message: None,
            }],
            &allocator,
        );
        Self {
            message: Str::from_str_in(message, &allocator),
            help_message: None,
            codeframe: None,
            labels,
            severity: RawErrorSeverity::Error,
        }
    }

    pub fn from_diagnostics_in(
        diagnostics: impl IntoIterator<Item = OxcDiagnostic>,
        source_text: &str,
        filename: &str,
        include_codeframes: bool,
        allocator: &'a Allocator,
    ) -> ArenaVec<'a, Self> {
        let mut iter = diagnostics.into_iter().peekable();
        if iter.peek().is_none() {
            return ArenaVec::new_in(&allocator);
        }
        let named_source = include_codeframes
            .then(|| Arc::new(NamedSource::new(filename, source_text.to_string())));

        ArenaVec::from_iter_in(
            iter.map(|diagnostic| {
                let labels = ArenaVec::from_iter_in(
                    diagnostic
                        .labels
                        .iter()
                        .map(|label| RawErrorLabel::from_in(label, allocator)),
                    &allocator,
                );
                let severity = RawErrorSeverity::from(diagnostic.severity);
                let message = Str::from_str_in(diagnostic.message.as_ref(), &allocator);
                let help_message = diagnostic
                    .help
                    .as_ref()
                    .map(|help| Str::from_str_in(help.as_ref(), &allocator));
                let codeframe = named_source.as_ref().map(|src| {
                    let rendered = diagnostic.render_with_source_code(Arc::clone(src));
                    Str::from_str_in(rendered.as_str(), &allocator)
                });
                Self {
                    message,
                    help_message,
                    codeframe,
                    labels,
                    severity,
                }
            }),
            &allocator,
        )
    }
}

#[repr(C)]
pub struct EcmaScriptModule<'a> {
    pub static_imports: ArenaVec<'a, StaticImport<'a>>,
    pub static_exports: ArenaVec<'a, StaticExport<'a>>,
    pub dynamic_imports: ArenaVec<'a, DynamicImport>,
    pub import_metas: ArenaVec<'a, Span>,
    pub has_module_syntax: bool,
}

#[repr(C)]
pub struct StaticImport<'a> {
    pub span: Span,
    pub module_request: NameSpan<'a>,
    pub entries: ArenaVec<'a, ImportEntry<'a>>,
}

#[repr(C)]
pub struct StaticExport<'a> {
    pub span: Span,
    pub entries: ArenaVec<'a, ExportEntry<'a>>,
}

impl<'a> FromIn<'a, ModuleRecord<'a>> for EcmaScriptModule<'a> {
    fn from_in(record: ModuleRecord<'a>, allocator: &'a Allocator) -> Self {
        let static_imports_iter =
            record
                .requested_modules
                .iter()
                .flat_map(|(name, requested_modules)| {
                    requested_modules.iter().filter(|m| m.is_import).map(|m| {
                        let entries = record
                            .import_entries
                            .iter()
                            .filter(|e| e.statement_span == m.statement_span)
                            .cloned();
                        let entries = ArenaVec::from_iter_in(entries, &allocator);
                        StaticImport {
                            span: m.statement_span,
                            module_request: NameSpan {
                                name: *name,
                                span: m.span,
                            },
                            entries,
                        }
                    })
                });
        let mut static_imports = ArenaVec::from_iter_in(static_imports_iter, &allocator);
        static_imports.sort_unstable_by_key(|e| e.span.start);

        let static_exports_iter = record
            .local_export_entries
            .iter()
            .chain(&record.indirect_export_entries)
            .chain(&record.star_export_entries)
            .fold(
                FxHashMap::<Span, ArenaVec<'a, ExportEntry<'a>>>::default(),
                |mut acc, e| {
                    acc.entry(e.statement_span)
                        .or_insert_with(|| ArenaVec::new_in(&allocator))
                        .push(e.clone());
                    acc
                },
            )
            .into_iter()
            .map(|(span, entries)| StaticExport { span, entries });
        let mut static_exports = ArenaVec::from_iter_in(static_exports_iter, &allocator);
        static_exports.sort_unstable_by_key(|e| e.span.start);

        Self {
            static_imports,
            static_exports,
            dynamic_imports: record.dynamic_imports,
            import_metas: record.import_metas,
            has_module_syntax: record.has_module_syntax,
        }
    }
}

/// ESTree token kind discriminant stored in [`SerializedToken::kind`].
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SerializedTokenKind {
    Identifier = 0,
    Keyword = 1,
    PrivateIdentifier = 2,
    Punctuator = 3,
    Numeric = 4,
    BigInt = 5,
    String = 6,
    Boolean = 7,
    Null = 8,
    RegularExpression = 9,
    Template = 10,
    JSXText = 11,
}

/// Compact 12-byte token record allocated in the arena when `tokens` is enabled.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SerializedToken {
    pub start: u32,
    pub end: u32,
    pub kind: u8,
    pub escaped: u8,
    pub _pad: [u8; 2],
}

impl SerializedToken {
    pub fn from_lexer_token(token: Token) -> Option<Self> {
        let escaped = token.escaped();
        let kind = classify_token_kind(token.kind(), escaped)?;
        Some(Self {
            start: token.start(),
            end: token.end(),
            kind: kind as u8,
            escaped: u8::from(escaped),
            _pad: [0, 0],
        })
    }
}

fn classify_token_kind(kind: Kind, escaped: bool) -> Option<SerializedTokenKind> {
    if escaped && kind.is_identifier_name() {
        return Some(SerializedTokenKind::Identifier);
    }
    match kind {
        Kind::Eof | Kind::Undetermined | Kind::Skip | Kind::HashbangComment => None,
        Kind::Ident => Some(SerializedTokenKind::Identifier),
        Kind::PrivateIdentifier => Some(SerializedTokenKind::PrivateIdentifier),
        Kind::True | Kind::False => Some(SerializedTokenKind::Boolean),
        Kind::Null => Some(SerializedTokenKind::Null),
        Kind::Str => Some(SerializedTokenKind::String),
        Kind::RegExp => Some(SerializedTokenKind::RegularExpression),
        Kind::NoSubstitutionTemplate
        | Kind::TemplateHead
        | Kind::TemplateMiddle
        | Kind::TemplateTail => Some(SerializedTokenKind::Template),
        Kind::JSXText => Some(SerializedTokenKind::JSXText),
        Kind::DecimalBigInt | Kind::BinaryBigInt | Kind::OctalBigInt | Kind::HexBigInt => {
            Some(SerializedTokenKind::BigInt)
        }
        k if k.is_number() => Some(SerializedTokenKind::Numeric),
        k if k.is_reserved_keyword() => Some(SerializedTokenKind::Keyword),
        k if k.is_identifier_name() => Some(SerializedTokenKind::Identifier),
        _ => Some(SerializedTokenKind::Punctuator),
    }
}
