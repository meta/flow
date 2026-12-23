/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! UTF-8 byte offset to UTF-16 code unit offset conversion.
//!
//! Follows upstream Oxc's `Utf8ToUtf16` design:
//! - Fast 32-byte chunked ASCII check skips all conversion work on pure-ASCII files.
//! - For non-ASCII files, builds a compact sorted translation table and converts
//!   AST, comment, module-record, diagnostic, and token spans in ascending order.

use std::cmp::min;

use flow_oxc_ast::ast::Comment;
use flow_oxc_ast::ast::Program;
use flow_oxc_span::Span;
use flow_oxc_syntax::module_record::ExportExportName;
use flow_oxc_syntax::module_record::ExportImportName;
use flow_oxc_syntax::module_record::ExportLocalName;
use flow_oxc_syntax::module_record::ImportImportName;
use flow_oxc_syntax::module_record::ModuleRecord;

use crate::generated::utf8_to_utf16_visit;
use crate::raw_transfer_types::RawError;
use crate::raw_transfer_types::SerializedToken;

#[derive(Clone, Copy, Debug)]
struct Translation {
    utf8_offset: u32,
    utf16_difference: u32,
}

/// Conversion table from UTF-8 byte offsets to UTF-16 code unit offsets.
pub struct Utf8ToUtf16 {
    translations: Vec<Translation>,
}

impl Utf8ToUtf16 {
    pub fn new(source_text: &str) -> Self {
        let bytes = source_text.as_bytes();
        let mut translations = Vec::new();
        let mut utf16_difference = 0u32;

        // Scan in 32-byte chunks so ASCII files stay on a tight vectorizable loop.
        let (chunks, rem) = bytes.as_chunks::<32>();
        let mut chunk_offset = 0usize;
        for chunk in chunks {
            let mut or_bits = 0u8;
            for &b in chunk {
                or_bits |= b;
            }
            if or_bits >= 0x80 {
                if translations.is_empty() {
                    translations.push(Translation {
                        utf8_offset: 0,
                        utf16_difference: 0,
                    });
                }
                process_slice(
                    chunk,
                    chunk_offset,
                    &mut utf16_difference,
                    &mut translations,
                );
            }
            chunk_offset += 32;
        }

        if rem.iter().any(|&b| b >= 0x80) {
            if translations.is_empty() {
                translations.push(Translation {
                    utf8_offset: 0,
                    utf16_difference: 0,
                });
            }
            process_slice(rem, chunk_offset, &mut utf16_difference, &mut translations);
        }

        Self { translations }
    }

    pub fn has_non_ascii(&self) -> bool {
        !self.translations.is_empty()
    }

    pub fn converter(&self) -> Option<Utf8ToUtf16Converter<'_>> {
        if self.translations.len() < 2 {
            None
        } else {
            Some(Utf8ToUtf16Converter::new(&self.translations))
        }
    }

    pub fn convert_all(
        &self,
        program: &mut Program<'_>,
        comments: &mut [Comment],
        module_record: &mut ModuleRecord<'_>,
        errors: &mut [RawError<'_>],
        tokens: &mut [SerializedToken],
        component_spans: &mut [Span],
        hook_spans: &mut [Span],
    ) {
        let Some(mut converter) = self.converter() else {
            return;
        };

        utf8_to_utf16_visit::convert_program(program, &mut converter);

        converter.reset();
        for comment in comments {
            converter.convert_span(&mut comment.span);
        }

        converter.reset();
        convert_module_record(module_record, &mut converter);

        if !errors.is_empty() {
            converter.reset();
            for error in errors {
                for label in &mut error.labels {
                    converter.convert_span(&mut label.span);
                }
            }
        }

        if !tokens.is_empty() {
            converter.reset();
            for token in tokens {
                converter.convert_offset(&mut token.start);
                converter.convert_offset(&mut token.end);
            }
        }

        if !component_spans.is_empty() {
            for span in component_spans {
                converter.reset();
                converter.convert_span(span);
            }
        }

        if !hook_spans.is_empty() {
            for span in hook_spans {
                converter.reset();
                converter.convert_span(span);
            }
        }
    }
}

fn process_slice(
    slice: &[u8],
    start_offset: usize,
    utf16_difference: &mut u32,
    translations: &mut Vec<Translation>,
) {
    for (index, &byte) in slice.iter().enumerate() {
        if byte >= 0xC0 {
            let diff = u32::from(byte >= 0xE0) + 1;
            *utf16_difference += diff;
            let bytes_in_char = diff as usize + usize::from(byte >= 0xF0) + 1;
            let utf8_offset = (start_offset + index + bytes_in_char) as u32;
            translations.push(Translation {
                utf8_offset,
                utf16_difference: *utf16_difference,
            });
        }
    }
}

/// Stateful offset converter optimized for ascending offsets.
pub struct Utf8ToUtf16Converter<'t> {
    translations: &'t [Translation],
    range_start_utf8: u32,
    range_len_utf8: u32,
    range_start_utf16: u32,
    index: usize,
}

impl<'t> Utf8ToUtf16Converter<'t> {
    fn new(translations: &'t [Translation]) -> Self {
        let range_len_utf8 = translations[1].utf8_offset;
        Self {
            translations,
            range_start_utf8: 0,
            range_len_utf8,
            range_start_utf16: 0,
            index: 0,
        }
    }

    pub fn reset(&mut self) {
        self.range_start_utf8 = 0;
        self.range_len_utf8 = self.translations[1].utf8_offset;
        self.range_start_utf16 = 0;
        self.index = 0;
    }

    #[inline(always)]
    pub fn convert_offset(&mut self, offset: &mut u32) {
        let offset_in_range = offset.wrapping_sub(self.range_start_utf8);
        if offset_in_range < self.range_len_utf8 {
            *offset = self.range_start_utf16 + offset_in_range;
        } else {
            self.convert_offset_slow(offset);
        }
    }

    #[inline(always)]
    pub fn convert_span(&mut self, span: &mut Span) {
        self.convert_offset(&mut span.start);
        self.convert_offset(&mut span.end);
    }

    #[cold]
    #[inline(never)]
    fn convert_offset_slow(&mut self, offset: &mut u32) {
        let utf8 = *offset;
        let index = if utf8 < self.range_start_utf8 {
            self.find_range_before(utf8)
        } else {
            self.find_range_after(utf8)
        };
        let entry = self.translations[index];
        let next_utf8 = self
            .translations
            .get(index + 1)
            .map_or(u32::MAX, |next| next.utf8_offset);

        self.index = index;
        self.range_start_utf8 = entry.utf8_offset;
        self.range_start_utf16 = entry.utf8_offset - entry.utf16_difference;
        self.range_len_utf8 = next_utf8 - entry.utf8_offset;

        *offset = utf8 - entry.utf16_difference;
    }

    fn find_range_after(&self, utf8: u32) -> usize {
        // Linear probe a few steps ahead (common case: advancing one non-ASCII char at a time).
        let start = self.index + 1;
        let linear_end = min(self.index + 8, self.translations.len());
        if let Some(slice) = self.translations.get(start..linear_end) {
            for (offset, entry) in slice.iter().enumerate() {
                if entry.utf8_offset > utf8 {
                    return start + offset - 1;
                }
            }
        }
        let slice = &self.translations[self.index..];
        let pos = slice.partition_point(|t| t.utf8_offset <= utf8);
        self.index + pos.saturating_sub(1)
    }

    fn find_range_before(&self, utf8: u32) -> usize {
        let slice = &self.translations[..=self.index];
        let pos = slice.partition_point(|t| t.utf8_offset <= utf8);
        pos.saturating_sub(1)
    }
}

fn convert_module_record(record: &mut ModuleRecord<'_>, converter: &mut Utf8ToUtf16Converter<'_>) {
    for requested_modules in record.requested_modules.values_mut() {
        for requested in requested_modules {
            converter.convert_span(&mut requested.span);
            converter.convert_span(&mut requested.statement_span);
        }
    }
    for entry in &mut record.import_entries {
        converter.convert_span(&mut entry.statement_span);
        converter.convert_span(&mut entry.module_request.span);
        match &mut entry.import_name {
            ImportImportName::Name(ns) => converter.convert_span(&mut ns.span),
            ImportImportName::Default(span) | ImportImportName::Source(span) => {
                converter.convert_span(span);
            }
            ImportImportName::NamespaceObject => {}
        }
        converter.convert_span(&mut entry.local_name.span);
    }
    for entry in record
        .local_export_entries
        .iter_mut()
        .chain(&mut record.indirect_export_entries)
        .chain(&mut record.star_export_entries)
    {
        converter.convert_span(&mut entry.statement_span);
        converter.convert_span(&mut entry.span);
        if let Some(mr) = &mut entry.module_request {
            converter.convert_span(&mut mr.span);
        }
        match &mut entry.import_name {
            ExportImportName::Name(ns) => converter.convert_span(&mut ns.span),
            ExportImportName::Source(span) => converter.convert_span(span),
            ExportImportName::All | ExportImportName::AllButDefault | ExportImportName::Null => {}
        }
        match &mut entry.export_name {
            ExportExportName::Name(ns) => converter.convert_span(&mut ns.span),
            ExportExportName::Default(span) => converter.convert_span(span),
            ExportExportName::Null => {}
        }
        match &mut entry.local_name {
            ExportLocalName::Name(ns) | ExportLocalName::Default(ns) => {
                converter.convert_span(&mut ns.span);
            }
            ExportLocalName::Null => {}
        }
    }
    for span in record.exported_bindings.values_mut() {
        converter.convert_span(span);
    }
    for dynamic_import in &mut record.dynamic_imports {
        converter.convert_span(&mut dynamic_import.span);
        converter.convert_span(&mut dynamic_import.module_request);
    }
    for import_meta in &mut record.import_metas {
        converter.convert_span(import_meta);
    }
}
