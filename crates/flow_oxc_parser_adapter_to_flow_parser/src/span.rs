/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Byte-offset [`Span`] to Flow [`Loc`] conversion.

use dupe::Dupe;
use flow_oxc_span::Span;
use flow_parser::file_key::FileKey;
use flow_parser::loc::Loc;
use flow_parser::loc::Position;

/// Converts UTF-8 byte offsets from `flow_oxc_span::Span` into 1-based line,
/// 0-based UTF-8 byte-column Flow [`Loc`]s.
pub struct SpanConverter<'a> {
    source_text: &'a str,
    file_key: Option<FileKey>,
    /// Starting byte offset of each 1-based line (`line_starts[0] == 0`).
    line_starts: Vec<u32>,
}

impl<'a> SpanConverter<'a> {
    pub fn new(source_text: &'a str, file_key: Option<FileKey>) -> Self {
        let mut line_starts = vec![0u32];
        let bytes = source_text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\n' => {
                    i += 1;
                    line_starts.push(i as u32);
                }
                b'\r' => {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        i += 2;
                    } else {
                        i += 1;
                    }
                    line_starts.push(i as u32);
                }
                // UTF-8 encoding of U+2028 (LS: E2 80 A8) and U+2029 (PS: E2 80 A9)
                0xE2 if bytes.get(i + 1) == Some(&0x80)
                    && matches!(bytes.get(i + 2), Some(0xA8 | 0xA9)) =>
                {
                    i += 3;
                    line_starts.push(i as u32);
                }
                _ => {
                    i += 1;
                }
            }
        }
        Self {
            source_text,
            file_key,
            line_starts,
        }
    }

    pub fn source_text(&self) -> &'a str {
        self.source_text
    }

    pub fn file_key(&self) -> Option<FileKey> {
        self.file_key.dupe()
    }

    pub fn slice(&self, span: Span) -> &'a str {
        let len = self.source_text.len();
        let start = (span.start as usize).min(len);
        let end = (span.end as usize).min(len).max(start);
        self.source_text.get(start..end).unwrap_or("")
    }

    pub fn position(&self, offset: u32) -> Position {
        let clamped = offset.min(self.source_text.len() as u32);
        let line_idx = match self.line_starts.binary_search(&clamped) {
            Ok(idx) => idx,
            Err(idx) => idx.saturating_sub(1),
        };
        let line_start = self.line_starts[line_idx];
        Position {
            line: (line_idx + 1) as i32,
            column: (clamped - line_start) as i32,
        }
    }

    pub fn loc(&self, span: Span) -> Loc {
        Loc {
            source: self.file_key.dupe(),
            start: self.position(span.start),
            end: self.position(span.end),
        }
    }

    pub fn point_loc(&self, offset: u32) -> Loc {
        let pos = self.position(offset);
        Loc {
            source: self.file_key.dupe(),
            start: pos,
            end: pos,
        }
    }
}

/// Find the byte offset of the first `needle` byte inside `source[start..end]`,
/// ignoring comments.
pub(crate) fn find_token_byte(source: &str, start: u32, end: u32, needle: u8) -> Option<u32> {
    let slice = source.get(start as usize..end as usize)?;
    let bytes = slice.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() {
                if matches!(bytes[i], b'\n' | b'\r') {
                    i += 1;
                    break;
                }
                if bytes[i] == 0xE2
                    && bytes.get(i + 1) == Some(&0x80)
                    && matches!(bytes.get(i + 2), Some(0xA8 | 0xA9))
                {
                    i += 3;
                    break;
                }
                i += 1;
            }
        } else if bytes[i] == needle {
            return Some(start + i as u32);
        } else {
            i += 1;
        }
    }
    None
}

/// Return the byte offset of the first non-whitespace, non-comment token at or
/// after `start` in `source`.
pub(crate) fn skip_ws_and_comments(source: &str, start: u32) -> u32 {
    let Some(slice) = source.get(start as usize..) else {
        return start;
    };
    let bytes = slice.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
        } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() {
                if matches!(bytes[i], b'\n' | b'\r') {
                    i += 1;
                    break;
                }
                if bytes[i] == 0xE2
                    && bytes.get(i + 1) == Some(&0x80)
                    && matches!(bytes.get(i + 2), Some(0xA8 | 0xA9))
                {
                    i += 3;
                    break;
                }
                i += 1;
            }
        } else if bytes[i] == 0xE2
            && bytes.get(i + 1) == Some(&0x80)
            && matches!(bytes.get(i + 2), Some(0xA8 | 0xA9))
        {
            i += 3;
        } else {
            break;
        }
    }
    start + i as u32
}

/// Whether `s` begins with `keyword` followed by a non-identifier-character boundary.
pub(crate) fn starts_with_keyword(s: &str, keyword: &str) -> bool {
    let Some(after) = s.strip_prefix(keyword) else {
        return false;
    };
    after
        .chars()
        .next()
        .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '$'))
}

/// Find the span of the first occurrence of `keyword` (at identifier boundaries)
/// within `source[start..end]`, skipping comments.
pub(crate) fn find_keyword(source: &str, start: u32, end: u32, keyword: &str) -> Option<Span> {
    let mut pos = skip_ws_and_comments(source, start);
    while pos < end {
        let rest = source.get(pos as usize..end as usize)?;
        if starts_with_keyword(rest, keyword) {
            return Some(Span::sized(pos, keyword.len() as u32));
        }
        // Advance past the current token (identifier or single char) and trailing ws/comments.
        let mut chars = rest.chars();
        let first = chars.next()?;
        let step = if first.is_alphanumeric() || first == '_' || first == '$' {
            first.len_utf8()
                + chars
                    .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                    .map(char::len_utf8)
                    .sum::<usize>()
        } else {
            first.len_utf8()
        };
        pos = skip_ws_and_comments(source, pos + step as u32);
    }
    None
}

/// Strip a single trailing `;` (and any immediately preceding ASCII whitespace) from `span`.
pub(crate) fn trim_trailing_semicolon(source: &str, span: Span) -> Span {
    let Some(slice) = source.get(span.start as usize..span.end as usize) else {
        return span;
    };
    if let Some(without_semi) = slice.strip_suffix(';') {
        let trimmed_len = without_semi.trim_end().len() as u32;
        Span::new(span.start, span.start + trimmed_len)
    } else {
        span
    }
}

/// Strip a single trailing `;` or `,` (and any immediately preceding ASCII whitespace) from `span`.
pub(crate) fn trim_trailing_member_separator(source: &str, span: Span) -> Span {
    let Some(slice) = source.get(span.start as usize..span.end as usize) else {
        return span;
    };
    if let Some(without_sep) = slice.strip_suffix([';', ',']) {
        let trimmed_len = without_sep.trim_end().len() as u32;
        Span::new(span.start, span.start + trimmed_len)
    } else {
        span
    }
}
