/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Direct WASM32 raw-transfer wrapper around `flow_oxc_parser`.
//!
//! Uses `flow_oxc_parser` directly with a reusable arena allocator and zero-copy
//! linear-memory raw transfer (adapted from upstream Oxc's native raw-transfer
//! strategy for 32-bit WASM linear memory).

pub mod babel_lowering;
pub mod generated;
pub mod options;
pub mod raw_transfer_types;
pub mod utf8_to_utf16;

use std::cell::RefCell;
use std::mem;
use std::ptr;
use std::str;

use flow_oxc_allocator::Allocator;
use flow_oxc_allocator::ArenaVec;
use flow_oxc_allocator::FromIn;
use flow_oxc_parser::ParseOptions;
use flow_oxc_parser::Parser;
use flow_oxc_parser::Source;
use flow_oxc_parser::config::RuntimeParserConfig;
use flow_oxc_span::Span;

use crate::babel_lowering::BabelLoweringOptions;
use crate::babel_lowering::ReactRuntimeTarget;
use crate::options::WasmParseOptions;
use crate::raw_transfer_types::EcmaScriptModule;
use crate::raw_transfer_types::RawError;
use crate::raw_transfer_types::RawTransferData;
use crate::raw_transfer_types::RawTransferMetadata;
use crate::raw_transfer_types::SerializedToken;
use crate::utf8_to_utf16::Utf8ToUtf16;

/// ABI version checked by the JS wrapper on load.
pub const ABI_VERSION: u32 = 2;

const DEFAULT_SOURCE_CAP: usize = 64 * 1024;
const MAX_RETAINED_SOURCE_CAP: usize = 1024 * 1024;
const DEFAULT_FILENAME_CAP: usize = 256;
const MAX_RETAINED_FILENAME_CAP: usize = 4 * 1024;
const DEFAULT_ALLOCATOR_CAP: usize = 256 * 1024;

struct WasmParserState {
    source_buf: Vec<u8>,
    filename_buf: Vec<u8>,
    allocator: Allocator,
    metadata: RawTransferMetadata,
}

impl WasmParserState {
    fn new() -> Self {
        Self {
            source_buf: Vec::with_capacity(DEFAULT_SOURCE_CAP),
            filename_buf: Vec::with_capacity(DEFAULT_FILENAME_CAP),
            allocator: Allocator::with_capacity(DEFAULT_ALLOCATOR_CAP),
            metadata: RawTransferMetadata::default(),
        }
    }
}

thread_local! {
    static STATE: RefCell<WasmParserState> = RefCell::new(WasmParserState::new());
}

/// Core parse routine usable both from the WASM C ABI and native Rust tests.
pub fn parse_into_arena<'a>(
    allocator: &'a Allocator,
    filename: &str,
    source_text: &'a str,
    options: WasmParseOptions,
) -> (
    &'a RawTransferData<'a>,
    Option<&'a [SerializedToken]>,
    RawTransferMetadata,
) {
    let source_type = options.resolve_source_type(filename);
    let oxc_options = ParseOptions {
        preserve_parens: options.preserve_parens,
        allow_return_outside_function: options.allow_return_outside_function,
        enable_ident_hashes: false,
        build_module_record: true,
        flow_comment_syntax: options.flow_comment_syntax,
        ..ParseOptions::default()
    };

    let ret = Parser::new(allocator, source_text, source_type)
        .with_options(oxc_options)
        .with_config(RuntimeParserConfig::new(options.tokens))
        .parse();

    let mut program = ret.program;
    let mut module_record = ret
        .module_record
        .expect("build_module_record is enabled for wasm raw transfer");
    let is_flow = ret.is_flow_language;
    let is_ts = options.is_ts_ast(program.source_type, is_flow);
    let fatal_error = ret.fatal_error;

    let mut comments = mem::replace(&mut program.comments, ArenaVec::new_in(&allocator));

    let mut errors = RawError::from_diagnostics_in(
        ret.diagnostics,
        source_text,
        filename,
        options.codeframes,
        allocator,
    );

    let mut component_spans_vec: ArenaVec<'a, Span> = ArenaVec::new_in(&allocator);
    let mut hook_spans_vec: ArenaVec<'a, Span> = ArenaVec::new_in(&allocator);
    if options.babel_lower && !fatal_error {
        let lower_opts = BabelLoweringOptions {
            lower_enums: options.lower_enums,
            custom_enum_runtime: options.custom_enum_runtime,
            react_runtime_target: if options.react_19 {
                ReactRuntimeTarget::React19
            } else {
                ReactRuntimeTarget::React18
            },
        };
        match babel_lowering::lower_program(allocator, source_text, &mut program, lower_opts) {
            Ok(meta) => {
                if !meta.component_spans.is_empty() {
                    component_spans_vec = ArenaVec::from_iter_in(meta.component_spans, &allocator);
                }
                if !meta.hook_spans.is_empty() {
                    hook_spans_vec = ArenaVec::from_iter_in(meta.hook_spans, &allocator);
                }
            }
            Err(err) => {
                errors.push(RawError::from_lowering_error_in(
                    err.span,
                    &err.message,
                    allocator,
                ));
            }
        }
    }

    let mut serialized_tokens = if options.tokens {
        ArenaVec::from_iter_in(
            ret.tokens
                .iter()
                .filter_map(|&tok| SerializedToken::from_lexer_token(tok)),
            &allocator,
        )
    } else {
        ArenaVec::new_in(&allocator)
    };

    let utf8_to_utf16 = Utf8ToUtf16::new(source_text);
    let has_non_ascii = utf8_to_utf16.has_non_ascii();
    if has_non_ascii {
        utf8_to_utf16.convert_all(
            &mut program,
            &mut comments,
            &mut module_record,
            &mut errors,
            &mut serialized_tokens,
            &mut component_spans_vec,
            &mut hook_spans_vec,
        );
    }

    let module = EcmaScriptModule::from_in(module_record, allocator);

    let (tokens_slice, tokens_offset, tokens_len) = if options.tokens {
        let slice = serialized_tokens.into_arena_slice();
        let offset = slice.as_ptr() as usize as u32;
        let len = slice.len() as u32;
        (Some(slice), offset, len)
    } else {
        (None, 0, 0)
    };

    let (component_spans_offset, component_spans_len) = if !component_spans_vec.is_empty() {
        let slice = component_spans_vec.into_arena_slice();
        (slice.as_ptr() as usize as u32, slice.len() as u32)
    } else {
        (0, 0)
    };

    let (hook_spans_offset, hook_spans_len) = if !hook_spans_vec.is_empty() {
        let slice = hook_spans_vec.into_arena_slice();
        (slice.as_ptr() as usize as u32, slice.len() as u32)
    } else {
        (0, 0)
    };

    let source_offset = program.source_text.as_ptr() as usize as u32;
    let source_len = program.source_text.len() as u32;

    let data = allocator.alloc(RawTransferData {
        program,
        comments,
        module,
        errors,
    });
    let data_offset = ptr::from_ref(data) as usize as u32;

    let metadata = RawTransferMetadata {
        data_offset,
        source_offset,
        source_len,
        tokens_offset,
        tokens_len,
        is_ts: u8::from(is_ts),
        is_flow: u8::from(is_flow),
        fatal_error: u8::from(fatal_error),
        has_non_ascii: u8::from(has_non_ascii),
        component_spans_offset,
        component_spans_len,
        hook_spans_offset,
        hook_spans_len,
    };

    (data, tokens_slice, metadata)
}

/// Return the raw-transfer ABI version.
#[unsafe(no_mangle)]
pub extern "C" fn abi_version() -> u32 {
    ABI_VERSION
}

/// Ensure the reusable source buffer has capacity for `len` bytes plus lexer padding,
/// and return its pointer in WASM linear memory.
#[unsafe(no_mangle)]
pub extern "C" fn alloc_source(len: usize) -> *mut u8 {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        let total = len.saturating_add(Source::PADDING);
        if state.source_buf.len() < total {
            state.source_buf.resize(total, 0);
        }
        state.source_buf.as_mut_ptr()
    })
}

/// Ensure the reusable filename buffer has capacity for `len` bytes, and return its pointer.
#[unsafe(no_mangle)]
pub extern "C" fn alloc_filename(len: usize) -> *mut u8 {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if state.filename_buf.len() < len {
            state.filename_buf.resize(len, 0);
        }
        state.filename_buf.as_mut_ptr()
    })
}

/// Reset the reusable arena allocator and shrink oversized scratch buffers to reclaim memory.
#[unsafe(no_mangle)]
pub extern "C" fn reset_allocator() {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        if state.source_buf.capacity() > MAX_RETAINED_SOURCE_CAP {
            state.source_buf = Vec::with_capacity(DEFAULT_SOURCE_CAP);
        }
        if state.filename_buf.capacity() > MAX_RETAINED_FILENAME_CAP {
            state.filename_buf = Vec::with_capacity(DEFAULT_FILENAME_CAP);
        }
        state.allocator = Allocator::with_capacity(DEFAULT_ALLOCATOR_CAP);
    });
}

/// Parse the source bytes previously written into `alloc_source(source_len)` and
/// `alloc_filename(filename_len)` directly into the reusable arena, returning a
/// pointer to [`RawTransferMetadata`] in WASM linear memory.
#[unsafe(no_mangle)]
pub extern "C" fn parse_raw(
    source_len: usize,
    filename_len: usize,
    flags: u32,
    lang_and_mode: u32,
) -> *const RawTransferMetadata {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.allocator.reset();

        // Zero trailing padding bytes if needed for SIMD/lexer safety.
        let pad_end = source_len.saturating_add(Source::PADDING);
        if state.source_buf.len() < pad_end {
            state.source_buf.resize(pad_end, 0);
        } else {
            state.source_buf[source_len..pad_end].fill(0);
        }

        let options = WasmParseOptions::from_abi(flags, lang_and_mode);

        // Borrow `source_buf`, `filename_buf`, and `allocator` as disjoint fields of `state`.
        let WasmParserState {
            source_buf,
            filename_buf,
            allocator,
            metadata,
        } = &mut *state;

        let filename = if filename_len == 0 || filename_len > filename_buf.len() {
            ""
        } else {
            str::from_utf8(&filename_buf[..filename_len]).unwrap_or("")
        };

        let Ok(source_text) = str::from_utf8(&source_buf[..source_len]) else {
            *metadata = RawTransferMetadata::default();
            return ptr::from_ref(metadata);
        };

        let (_, _, new_meta) = parse_into_arena(allocator, filename, source_text, options);
        *metadata = new_meta;
        ptr::from_ref(metadata)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::FLAG_ALLOW_RETURN_OUTSIDE_FUNCTION;
    use crate::options::FLAG_CODEFRAMES;
    use crate::options::FLAG_PRESERVE_PARENS;
    use crate::options::FLAG_TOKENS;

    #[test]
    fn parse_flow_features_directly() {
        let alloc = Allocator::default();
        let src = r#"// @flow
import type { Foo } from './foo';
opaque type ID: string = string;
enum Color of string { Red = 'red', Blue = 'blue' }
component Button(label: string, ...rest: { disabled?: ?boolean, ... }) renders React.Node {
  const x = match (label) {
    'ok' => (1 as number),
    _ => 2,
  };
  return <div />;
}
export type { ID };
"#;
        let opts = WasmParseOptions::from_abi(FLAG_PRESERVE_PARENS | FLAG_TOKENS, 0);
        let (data, tokens, meta) = parse_into_arena(&alloc, "test.js", src, opts);
        assert_eq!(meta.is_flow, 1);
        assert_eq!(meta.is_ts, 1);
        let msgs: Vec<&str> = data.errors.iter().map(|e| e.message.as_str()).collect();
        assert!(msgs.is_empty(), "unexpected errors: {msgs:?}");
        assert_eq!(meta.fatal_error, 0);
        assert!(data.module.has_module_syntax);
        assert_eq!(data.module.static_imports.len(), 1);
        assert_eq!(data.module.static_exports.len(), 1);
        assert_eq!(data.comments.len(), 1);
        assert!(tokens.is_some_and(|t| !t.is_empty()));
    }

    #[test]
    fn utf8_to_utf16_converts_emoji_and_multibyte_spans() {
        let alloc = Allocator::default();
        // 'a' (1B/1U16), '£' (2B/1U16), 'ऊ' (3B/1U16), '🤨' (4B/2U16)
        let src = "const x = '£ऊ🤨'; const y = 1;";
        let opts = WasmParseOptions::from_abi(FLAG_PRESERVE_PARENS | FLAG_TOKENS, 1);
        let (data, tokens, meta) = parse_into_arena(&alloc, "test.js", src, opts);
        assert_eq!(meta.has_non_ascii, 1);
        assert!(data.errors.is_empty());
        let expected_utf16_len = src.encode_utf16().count() as u32;
        assert_eq!(data.program.span.start, 0);
        assert_eq!(data.program.span.end, expected_utf16_len);
        assert_eq!(data.program.body.len(), 2);
        // Second statement starts right after "const x = '£ऊ🤨'; "
        let second_stmt_utf16_start = "const x = '£ऊ🤨'; ".encode_utf16().count() as u32;
        let flow_oxc_ast::ast::Statement::VariableDeclaration(decl) = &data.program.body[1] else {
            panic!("expected second statement to be VariableDeclaration");
        };
        assert_eq!(decl.span.start, second_stmt_utf16_start);
        assert_eq!(decl.span.end, expected_utf16_len);

        // Verify token spans match UTF-16 offsets too.
        let tokens = tokens.expect("tokens enabled");
        let last = tokens.last().expect("non-empty tokens");
        assert_eq!(last.end, expected_utf16_len);
    }

    #[test]
    fn parse_errors_and_options() {
        let alloc = Allocator::default();
        // Top-level return allowed when flag set.
        let opts = WasmParseOptions::from_abi(
            FLAG_PRESERVE_PARENS | FLAG_ALLOW_RETURN_OUTSIDE_FUNCTION,
            1 | (1 << 4),
        );
        let (data, _, _) = parse_into_arena(&alloc, "script.js", "return 42;", opts);
        assert!(data.errors.is_empty());

        // Syntax error with codeframe enabled.
        let opts_err = WasmParseOptions::from_abi(FLAG_PRESERVE_PARENS | FLAG_CODEFRAMES, 0);
        let (data_err, _, _) = parse_into_arena(&alloc, "bad.js", "const = ;", opts_err);
        assert!(!data_err.errors.is_empty());
        assert!(data_err.errors[0].codeframe.is_some());
    }

    #[test]
    fn flow_mode_all_forces_flow_without_pragma() {
        let alloc = Allocator::default();
        let src = "type T = ?string; const x: T = null;";
        // flow_mode = 1 (All) -> bits 8..12 = 1 << 8
        let opts = WasmParseOptions::from_abi(FLAG_PRESERVE_PARENS, 1 << 8);
        let (data, _, meta) = parse_into_arena(&alloc, "no_pragma.js", src, opts);
        assert_eq!(meta.is_flow, 1);
        assert_eq!(meta.is_ts, 1);
        assert!(data.errors.is_empty());
    }

    #[test]
    fn js_flow_extension_enables_flow() {
        let alloc = Allocator::default();
        let src = "declare export opaque type Foo: number;";
        let opts = WasmParseOptions::from_abi(FLAG_PRESERVE_PARENS, 0);
        let (data, _, meta) = parse_into_arena(&alloc, "lib.js.flow", src, opts);
        assert_eq!(meta.is_flow, 1);
        assert!(data.errors.is_empty());
    }
}
