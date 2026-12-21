/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

/// Scan `code`'s docblock for an `@flow` pragma. Mirrors C++ hermes-parser
/// `parser::hasFlowPragma` + `parser::getCommentsInDocBlock` semantics
/// (`xplat/static_h/lib/Parser/FlowHelpers.cpp:17-82`): walk leading
/// whitespace, `//` and `/* ... */` comments, and directive-prologue string
/// literals (each optionally followed by `;`) up to the first non-directive
/// token, then in each collected comment search for `@flow` followed by a
/// non-word boundary (end of comment, or any character outside
/// `[A-Za-z0-9_]`).
pub fn has_flow_pragma(code: &str) -> bool {
    let code = code.strip_prefix('\u{FEFF}').unwrap_or(code);
    let code = match code.strip_prefix("#!") {
        Some(rest) => rest.find(['\n', '\r']).map_or("", |end| &rest[end..]),
        None => code,
    };
    let bytes = code.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        let ch = bytes[i];
        // Whitespace
        if ch == b' ' || ch == b'\t' || ch == b'\n' || ch == b'\r' {
            i += 1;
            continue;
        }
        // Comments
        if ch == b'/' && i + 1 < len {
            let next = bytes[i + 1];
            if next == b'/' {
                i += 2;
                let start = i;
                while i < len {
                    let c = bytes[i];
                    if c == b'\n' || c == b'\r' {
                        break;
                    }
                    i += 1;
                }
                if comment_has_flow_pragma(bytes, start, i) {
                    return true;
                }
                continue;
            }
            if next == b'*' {
                i += 2;
                let start = i;
                while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                let end = i;
                if i + 1 < len {
                    i += 2; // skip the closing `*/`
                }
                if comment_has_flow_pragma(bytes, start, end) {
                    return true;
                }
                continue;
            }
        }
        // String-literal directive prologue
        if ch == b'"' || ch == b'\'' {
            let quote = ch;
            i += 1;
            while i < len {
                let c = bytes[i];
                if c == b'\\' && i + 1 < len {
                    // Skip the escape character; common case is `\"`/`\\`/`\n`.
                    i += 2;
                    continue;
                }
                if c == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        // Optional `;` between directives
        if ch == b';' {
            i += 1;
            continue;
        }
        // First non-directive token: stop. Anything past this point is
        // regular code, not docblock.
        break;
    }
    false
}

fn comment_has_flow_pragma(bytes: &[u8], start: usize, end: usize) -> bool {
    let needle = b"@flow";
    let mut from = start;
    while from + needle.len() <= end {
        // Manual indexOf (no allocations).
        let mut found_at = None;
        let mut search = from;
        while search + needle.len() <= end {
            if &bytes[search..search + needle.len()] == needle {
                found_at = Some(search);
                break;
            }
            search += 1;
        }
        let idx = match found_at {
            Some(i) => i,
            None => return false,
        };
        let after = idx + needle.len();
        if after >= end {
            return true;
        }
        let c = bytes[after];
        let is_word = c.is_ascii_digit() || c.is_ascii_alphabetic() || c == b'_';
        if !is_word {
            return true;
        }
        from = idx + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::has_flow_pragma;

    #[test]
    fn detects_flow_pragma_in_docblock() {
        assert!(has_flow_pragma("// @flow\nconst x = 1;"));
        assert!(has_flow_pragma("/* @flow strict-local */\nconst x = 1;"));
        assert!(has_flow_pragma(
            "\u{FEFF}#!/usr/bin/env node\n'use strict';\n// @flow\n"
        ));
        assert!(!has_flow_pragma("// @flower\nconst x = 1;"));
        assert!(!has_flow_pragma("const x = 1;\n// @flow\n"));
    }
}
