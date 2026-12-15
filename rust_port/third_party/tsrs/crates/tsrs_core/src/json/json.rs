// Go's json package wraps encoding/json/v2 (reflection-based). The port provides a JSON value
// type with Go-compatible encoding (v2 defaults: no HTML escaping, invalid UTF-8 allowed,
// ES6 number formatting) and a strict RFC 8259 parser.

use std::fmt::Write;

use rustc_hash::FxHashMap;

use super::{Entry, JsonMap};

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    Number(f64),
    /// An exact integer to encode as written (never produced by `unmarshal`): Go `int`/`int64` values that f64
    /// cannot hold, e.g. a `*int` option echoed back to an API client.
    Integer(i64),
    String(String),
    Array(Vec<Value>),
    Object(JsonMap),
}

pub fn marshal(v: &Value) -> Result<String, String> {
    marshal_with_capacity(v, 0)
}

/// `marshal` into a buffer that starts with `capacity` bytes, for callers that know roughly how large the output is.
pub fn marshal_with_capacity(v: &Value, capacity: usize) -> Result<String, String> {
    let mut out = String::with_capacity(capacity);
    write_value(&mut out, v, "", "", 0)?;
    Ok(out)
}

pub fn marshal_indent(v: &Value, prefix: &str, indent: &str) -> Result<String, String> {
    if prefix.is_empty() && indent.is_empty() {
        // WithIndentPrefix and WithIndent imply multiline output, so skip them.
        return marshal(v);
    }
    let mut out = String::new();
    write_value(&mut out, v, prefix, indent, 0)?;
    Ok(out)
}

/// Appends the compact (`marshal`) encoding of `v`, for writers that stream a large document piece by piece.
pub fn write_compact(out: &mut String, v: &Value) -> Result<(), String> {
    write_value(out, v, "", "", 0)
}

/// `marshal`, writing each number that has a literal in `lexemes` as that literal.
///
/// The value was read by `unmarshal_with_lexemes`; `lexemes` are by JSON pointer. Go writes a raw json.Value this
/// way: the encoder compacts it and leaves its numbers as written.
#[expect(clippy::implicit_hasher, reason = "The lexemes are those of a `Decoded`, an FxHashMap.")]
pub fn marshal_with_lexemes(
    v: &Value,
    lexemes: &FxHashMap<String, String>,
) -> Result<String, String> {
    if lexemes.is_empty() {
        return marshal(v);
    }
    let mut out = String::new();
    write_with_lexemes(&mut out, v, lexemes, &mut String::new())?;
    Ok(out)
}

fn write_with_lexemes(
    out: &mut String,
    v: &Value,
    lexemes: &FxHashMap<String, String>,
    pointer: &mut String,
) -> Result<(), String> {
    match v {
        Value::Number(_) => match lexemes.get(pointer.as_str()) {
            Some(literal) => out.push_str(literal),
            None => write_value(out, v, "", "", 0)?,
        },
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let len = pointer.len();
                let _ = write!(pointer, "/{i}");
                write_with_lexemes(out, item, lexemes, pointer)?;
                pointer.truncate(len);
            }
            out.push(']');
        }
        Value::Object(members) => {
            out.push('{');
            for (i, (k, item)) in members.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(out, k);
                out.push(':');
                let len = pointer.len();
                pointer.push('/');
                push_pointer_token(pointer, k);
                write_with_lexemes(out, item, lexemes, pointer)?;
                pointer.truncate(len);
            }
            out.push('}');
        }
        _ => write_value(out, v, "", "", 0)?,
    }
    Ok(())
}

// A JSON pointer reference token (RFC 6901): `~` and `/` escaped.
fn push_pointer_token(pointer: &mut String, name: &str) {
    for c in name.chars() {
        match c {
            '~' => pointer.push_str("~0"),
            '/' => pointer.push_str("~1"),
            c => pointer.push(c),
        }
    }
}

/// Appends the encoding of a string, as `marshal` writes `Value::String`.
pub fn write_compact_string(out: &mut String, s: &str) {
    write_string(out, s);
}

/// Appends the encoding of an integer, as `marshal` writes an integral `Value::Number` or a `Value::Integer`.
pub fn write_compact_int(out: &mut String, n: i64) {
    write_i64(out, n);
}

/// `json.Marshal` of a Go string.
pub fn marshal_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    write_string(&mut out, s);
    out
}

/// `json.Marshal` of a Go float64.
pub fn marshal_f64(f: f64) -> Result<String, String> {
    if !f.is_finite() {
        return Err(format!("json: cannot marshal invalid value: {f}"));
    }
    // Go's encoder keeps the sign of negative zero (`strconv.AppendFloat` gives `-0`); ECMAScript prints `0`.
    if f == 0.0 && f.is_sign_negative() {
        return Ok("-0".to_owned());
    }
    Ok(es6_number_string(f))
}

// ECMAScript Number::toString, the layout Go's encoder gives a float64. Its shortest digits are Go's: an exact tie
// takes the even digit, where Rust's `{:e}` rounds up (1000000000000000.25 is 1000000000000000.2 in Go, .3 with
// `{:e}`).
fn es6_number_string(f: f64) -> String {
    crate::jsnum::format_ecma_finite(f)
}

fn newline(out: &mut String, prefix: &str, indent: &str, depth: usize) {
    out.push('\n');
    out.push_str(prefix);
    out.extend(std::iter::repeat_n(indent, depth));
}

fn write_value(
    out: &mut String,
    v: &Value,
    prefix: &str,
    indent: &str,
    depth: usize,
) -> Result<(), String> {
    let multiline = !prefix.is_empty() || !indent.is_empty();
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        // An integral value below 1e21 prints as its digits (es6_number_string's first case); writing those directly
        // avoids the shortest-digits formatting and its allocations, which dominate large integer arrays.
        Value::Number(n)
            if n.fract() == 0.0
                && n.abs() < 9_007_199_254_740_992.0
                && !(*n == 0.0 && n.is_sign_negative()) =>
        {
            write_i64(out, *n as i64);
        }
        Value::Number(n) => out.push_str(&marshal_f64(*n)?),
        Value::Integer(n) => write_i64(out, *n),
        Value::String(s) => write_string(out, s),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if multiline {
                    newline(out, prefix, indent, depth + 1);
                }
                write_value(out, item, prefix, indent, depth + 1)?;
            }
            if multiline && !items.is_empty() {
                newline(out, prefix, indent, depth);
            }
            out.push(']');
        }
        Value::Object(members) => {
            out.push('{');
            for (i, (k, item)) in members.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if multiline {
                    newline(out, prefix, indent, depth + 1);
                }
                write_string(out, k);
                out.push(':');
                if multiline {
                    out.push(' ');
                }
                write_value(out, item, prefix, indent, depth + 1)?;
            }
            if multiline && !members.is_empty() {
                newline(out, prefix, indent, depth);
            }
            out.push('}');
        }
    }
    Ok(())
}

fn write_i64(out: &mut String, n: i64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    let mut m = n.unsigned_abs();
    loop {
        i -= 1;
        buf[i] = b'0' + (m % 10) as u8;
        m /= 10;
        if m == 0 {
            break;
        }
    }
    if n < 0 {
        out.push('-');
    }
    // Only ASCII digits were written.
    out.push_str(std::str::from_utf8(&buf[i..]).unwrap());
}

fn write_string(out: &mut String, s: &str) {
    out.push('"');
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // Copy the run of bytes that need no escaping in one go.
        let run = super::plain_ascii_len(&bytes[i..]);
        if run > 0 {
            out.push_str(&s[i..i + run]);
            i += run;
            continue;
        }
        let b = bytes[i];
        if b < 0x80 {
            match b {
                b'"' => out.push_str("\\\""),
                b'\\' => out.push_str("\\\\"),
                b'\x08' => out.push_str("\\b"),
                b'\x0c' => out.push_str("\\f"),
                b'\n' => out.push_str("\\n"),
                b'\r' => out.push_str("\\r"),
                b'\t' => out.push_str("\\t"),
                0..=0x1f => {
                    let _ = write!(out, "\\u{b:04x}");
                }
                _ => out.push(b as char),
            }
            i += 1;
            continue;
        }
        let (r, size) = crate::stringutil::decode_rune(&bytes[i..]);
        // AllowInvalidUTF8: invalid bytes are replaced with U+FFFD.
        crate::stringutil::push_rune(out, r);
        i += size;
    }
    out.push('"');
}

pub fn unmarshal(input: &str) -> Result<Value, String> {
    JsonParser::<false>::new(input.as_bytes()).parse_document()
}

/// A JSON document read by `unmarshal_with_lexemes`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decoded {
    pub value: Value,
    /// The literal of each number that is not a plain integer of at most 15 digits (it has a fraction, an exponent or
    /// more digits), by JSON pointer. Go decodes a Go integer only from plain integer syntax (`1.0` and `1e0` are
    /// invalid syntax) and exactly, which the f64 of such a literal cannot tell; every other number is a plain integer
    /// that its f64 holds exactly.
    pub lexemes: FxHashMap<String, String>,
}

/// `unmarshal`, keeping the literals that typed decoding needs (Go decodes from the raw value).
pub fn unmarshal_with_lexemes(input: &str) -> Result<Decoded, String> {
    let mut p = JsonParser::<true>::new(input.as_bytes());
    let value = p.parse_document()?;
    Ok(Decoded { value, lexemes: p.lexemes })
}

impl Decoded {
    /// The lexemes of member `name` of the top-level object, by JSON pointer within that member.
    pub fn member_lexemes(&self, name: &str) -> FxHashMap<String, String> {
        if self.lexemes.is_empty() {
            return FxHashMap::default();
        }
        let mut prefix = String::from("/");
        push_pointer_token(&mut prefix, name);
        self.lexemes
            .iter()
            .filter_map(|(pointer, lexeme)| {
                let pointer = pointer.strip_prefix(&prefix)?;
                (pointer.is_empty() || pointer.starts_with('/'))
                    .then(|| (pointer.to_string(), lexeme.clone()))
            })
            .collect()
    }
}

/// The f64 of a JSON number literal `text` (valid JSON number syntax), or `None` when it is out of range.
fn number_value(text: &str) -> Option<f64> {
    if let Some(n) = exact_integer_value(text) {
        return Some(n);
    }
    text.parse::<f64>().ok().filter(|f| f.is_finite())
}

/// Up to 15 digits without fraction or exponent is an integer that f64 holds exactly: its value, else `None`.
pub fn exact_integer_value(text: &str) -> Option<f64> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    if digits.len() > 15 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = digits.bytes().fold(0u64, |n, b| n * 10 + (b - b'0') as u64) as f64;
    Some(if text.starts_with('-') { -n } else { n })
}

// jsontext's maxNestingDepth: opening a container deeper than this is an error (state.go `errMaxDepth`). The
// limit also bounds the parser's recursion, so a deeply nested input cannot overflow the stack.
pub const MAX_NESTING_DEPTH: usize = 10000;

// With `LEXEMES`, the parser tracks the path to the value it reads and records the literals `Decoded::lexemes` keeps.
struct JsonParser<'a, const LEXEMES: bool> {
    s: &'a [u8],
    pos: usize,
    path: Vec<PathToken>,
    lexemes: FxHashMap<String, String>,
}

#[derive(Clone, Copy)]
enum PathToken {
    Index(usize),
    // The offset of the member name's opening quote; the name is decoded only for a pointer.
    Name(usize),
}

impl<'a, const LEXEMES: bool> JsonParser<'a, LEXEMES> {
    fn new(s: &'a [u8]) -> Self {
        JsonParser { s, pos: 0, path: Vec::new(), lexemes: FxHashMap::default() }
    }

    fn parse_document(&mut self) -> Result<Value, String> {
        self.skip_ws();
        let v = self.parse_value(0)?;
        self.skip_ws();
        if self.pos != self.s.len() {
            return Err(format!(
                "jsontext: invalid character after top-level value at offset {}",
                self.pos
            ));
        }
        Ok(v)
    }

    // The JSON pointer of the value being read.
    fn pointer(&self) -> String {
        let mut pointer = String::new();
        for &token in &self.path {
            pointer.push('/');
            match token {
                PathToken::Index(i) => {
                    let _ = write!(pointer, "{i}");
                }
                PathToken::Name(start) => {
                    let mut p = JsonParser::<false>::new(self.s);
                    p.pos = start;
                    push_pointer_token(&mut pointer, &p.parse_string().unwrap_or_default());
                }
            }
        }
        pointer
    }

    fn set_path_token(&mut self, token: PathToken) {
        if LEXEMES && let Some(last) = self.path.last_mut() {
            *last = token;
        }
    }

    fn skip_ws(&mut self) {
        self.pos += (self.pos..self.s.len())
            .take_while(|&index| matches!(self.s[index], b' ' | b'\t' | b'\n' | b'\r'))
            .count();
    }

    fn err<T>(&self, msg: &str) -> Result<T, String> {
        Err(format!("jsontext: {msg} at offset {}", self.pos))
    }

    // `depth` counts the containers enclosing the value.
    fn parse_value(&mut self, depth: usize) -> Result<Value, String> {
        if depth == MAX_NESTING_DEPTH && matches!(self.s.get(self.pos), Some(b'[' | b'{')) {
            return self.err("exceeded max depth");
        }
        match self.s.get(self.pos) {
            None => self.err("unexpected EOF"),
            Some(b'n') => self.literal("null", Value::Null),
            Some(b't') => self.literal("true", Value::Bool(true)),
            Some(b'f') => self.literal("false", Value::Bool(false)),
            Some(b'"') => Ok(Value::String(self.parse_string()?)),
            Some(b'[') => {
                self.pos += 1;
                let mut items = Vec::new();
                self.skip_ws();
                if self.s.get(self.pos) == Some(&b']') {
                    self.pos += 1;
                    return Ok(Value::Array(items));
                }
                if LEXEMES {
                    self.path.push(PathToken::Index(0));
                }
                loop {
                    self.skip_ws();
                    self.set_path_token(PathToken::Index(items.len()));
                    items.push(self.parse_value(depth + 1)?);
                    self.skip_ws();
                    match self.s.get(self.pos) {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {
                            self.pos += 1;
                            if LEXEMES {
                                self.path.pop();
                            }
                            return Ok(Value::Array(items));
                        }
                        _ => return self.err("invalid character in array"),
                    }
                }
            }
            Some(b'{') => {
                self.pos += 1;
                let mut members = JsonMap::default();
                self.skip_ws();
                if self.s.get(self.pos) == Some(&b'}') {
                    self.pos += 1;
                    return Ok(Value::Object(members));
                }
                if LEXEMES {
                    self.path.push(PathToken::Name(self.pos));
                }
                loop {
                    self.skip_ws();
                    if self.s.get(self.pos) != Some(&b'"') {
                        return self.err("invalid character in object key");
                    }
                    self.set_path_token(PathToken::Name(self.pos));
                    let key = self.parse_string()?;
                    self.skip_ws();
                    if self.s.get(self.pos) != Some(&b':') {
                        return self.err("missing colon after object key");
                    }
                    self.pos += 1;
                    self.skip_ws();
                    let value = self.parse_value(depth + 1)?;
                    match members.entry(key) {
                        Entry::Occupied(entry) => {
                            return self.err(&format!(
                                "duplicate object member name {}",
                                marshal_string(entry.key())
                            ));
                        }
                        Entry::Vacant(entry) => {
                            entry.insert(value);
                        }
                    }
                    self.skip_ws();
                    match self.s.get(self.pos) {
                        Some(b',') => self.pos += 1,
                        Some(b'}') => {
                            self.pos += 1;
                            if LEXEMES {
                                self.path.pop();
                            }
                            return Ok(Value::Object(members));
                        }
                        _ => return self.err("invalid character in object"),
                    }
                }
            }
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            Some(_) => self.err("invalid character at start of value"),
        }
    }

    fn literal(&mut self, lit: &str, v: Value) -> Result<Value, String> {
        if self.s[self.pos..].starts_with(lit.as_bytes()) {
            self.pos += lit.len();
            return Ok(v);
        }
        self.err("invalid literal")
    }

    fn parse_number(&mut self) -> Result<Value, String> {
        let start = self.pos;
        if self.s[self.pos] == b'-' {
            self.pos += 1;
        }
        let digits = |p: &mut Self| {
            let s = p.pos;
            p.pos += (p.pos..p.s.len()).take_while(|&index| p.s[index].is_ascii_digit()).count();
            p.pos - s
        };
        match self.s.get(self.pos) {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                digits(self);
            }
            _ => return self.err("invalid number"),
        }
        if self.s.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            if digits(self) == 0 {
                return self.err("invalid number");
            }
        }
        if matches!(self.s.get(self.pos), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.s.get(self.pos), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if digits(self) == 0 {
                return self.err("invalid number");
            }
        }
        let text = std::str::from_utf8(&self.s[start..self.pos]).unwrap();
        if LEXEMES && exact_integer_value(text).is_none() {
            let pointer = self.pointer();
            self.lexemes.insert(pointer, text.to_string());
        }
        match number_value(text) {
            Some(f) => Ok(Value::Number(f)),
            None => self.err("number out of range"),
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        if self.pos + 4 > self.s.len() {
            return self.err("invalid escape sequence");
        }
        // jsonwire.parseHexUint16: exactly four hex digits (`u32::from_str_radix` would take a leading '+').
        let mut v = 0;
        for &c in &self.s[self.pos..self.pos + 4] {
            let Some(digit) = (c as char).to_digit(16) else {
                return self.err("invalid escape sequence");
            };
            v = v * 16 + digit;
        }
        self.pos += 4;
        Ok(v)
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1; // opening quote
        let mut out = String::new();
        loop {
            let Some(&b) = self.s.get(self.pos) else {
                return self.err("unexpected EOF in string");
            };
            match b {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    let Some(&e) = self.s.get(self.pos) else {
                        return self.err("unexpected EOF in string");
                    };
                    self.pos += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\x08'),
                        b'f' => out.push('\x0c'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let mut r = self.hex4()?;
                            if (0xD800..0xDC00).contains(&r)
                                && self.s[self.pos..].starts_with(b"\\u")
                            {
                                let save = self.pos;
                                self.pos += 2;
                                let r2 = self.hex4()?;
                                if (0xDC00..0xE000).contains(&r2) {
                                    r = 0x10000 + ((r - 0xD800) << 10) + (r2 - 0xDC00);
                                } else {
                                    self.pos = save;
                                }
                            }
                            out.push(char::from_u32(r).unwrap_or('\u{FFFD}'));
                        }
                        _ => return self.err("invalid escape sequence"),
                    }
                }
                0..=0x1f => return self.err("invalid control character in string"),
                _ => {
                    let (r, size) = crate::stringutil::decode_rune(&self.s[self.pos..]);
                    crate::stringutil::push_rune(&mut out, r);
                    self.pos += size;
                }
            }
        }
    }
}
