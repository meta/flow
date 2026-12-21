use std::fmt;

use super::big;
use super::jsnum::*;
use crate::stringutil;

impl Number {
    // https://tc39.es/ecma262/2024/multipage/ecmascript-data-types-and-values.html#sec-numeric-types-number-tostring
    #[expect(
        clippy::float_cmp,
        reason = "Exact equality preserves JavaScript numeric identity; an epsilon comparison would merge distinct values."
    )]
    pub fn string(self) -> String {
        if self.is_nan() {
            return "NaN".to_string();
        } else if self.is_inf() {
            if self < Number(0.0) {
                return "-Infinity".to_string();
            }
            return "Infinity".to_string();
        }

        // Fast path: for safe integers, directly convert to string.
        if MIN_SAFE_INTEGER <= self && self <= MAX_SAFE_INTEGER {
            let i = self.0 as i64;
            if i as f64 == self.0 {
                return i.to_string();
            }
        }

        format_ecma_finite(self.0)
    }
}

/// Format a finite `f64` according to ECMA-262 `Number::toString` using `ryu`.
pub fn format_ecma_finite(f: f64) -> String {
    if f == 0.0 {
        return "0".to_owned();
    }
    if f < 0.0 {
        let mut out = String::from("-");
        out.push_str(&format_ecma_finite(-f));
        return out;
    }
    let mut buf = ryu::Buffer::new();
    let s = buf.format_finite(f);
    let (mantissa, exp) = match s.split_once('e') {
        Some((m, e)) => (m, e.parse::<i32>().expect("valid ryu exponent")),
        None => (s, 0),
    };
    let (int_part, frac_part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let mut all = String::with_capacity(int_part.len() + frac_part.len());
    all.push_str(int_part);
    all.push_str(frac_part);
    let trimmed_start = all.trim_start_matches('0');
    let leading_zeros = all.len() - trimmed_start.len();
    let digits = trimmed_start.trim_end_matches('0');
    if digits.is_empty() {
        return "0".to_owned();
    }
    // f = 0.<digits> * 10^n
    let n = exp + (int_part.len() as i32) - (leading_zeros as i32);
    let k = digits.len() as i32;
    if k <= n && n <= 21 {
        let mut out = String::with_capacity(n as usize);
        out.push_str(digits);
        for _ in 0..(n - k) {
            out.push('0');
        }
        out
    } else if 0 < n && n <= 21 {
        let split = n as usize;
        format!("{}.{}", &digits[..split], &digits[split..])
    } else if -6 < n && n <= 0 {
        let mut out = String::from("0.");
        for _ in 0..(-n) {
            out.push('0');
        }
        out.push_str(digits);
        out
    } else if k == 1 {
        let e = n - 1;
        if e >= 0 {
            format!("{digits}e+{e}")
        } else {
            format!("{digits}e{e}")
        }
    } else {
        let e = n - 1;
        if e >= 0 {
            format!("{}.{}e+{e}", &digits[..1], &digits[1..])
        } else {
            format!("{}.{}e{e}", &digits[..1], &digits[1..])
        }
    }
}

impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.string())
    }
}

// https://tc39.es/ecma262/2024/multipage/abstract-operations.html#sec-stringtonumber
pub fn from_string(s: &str) -> Number {
    // Keep JavaScript's whitespace, Infinity spelling and radix rules around
    // Rust's decimal float parser. Its accepted decimal forms already include
    // leading zeros, an omitted integer/fractional part and signed exponents.

    let s = trim_str_white_space(s);

    match s {
        "" => return Number(0.0),
        "Infinity" | "+Infinity" => return inf(1),
        "-Infinity" => return inf(-1),
        _ => {}
    }

    if let Some(result) =
        s.bytes().into_iter().find_map(|b| if is_number_byte(b) { None } else { Some(nan()) })
    {
        return result;
    }

    if let Some(n) = try_parse_int(s) {
        return n;
    }

    // Cut this off first so we can ensure -0 is returned as -0.
    let (mut s, negative) = cut_prefix(s, "-");

    if !negative {
        (s, _) = cut_prefix(s, "+");
    }

    if !s.as_bytes().first().is_some_and(|b| b.is_ascii_digit() || *b == b'.') {
        return nan();
    }

    let f = s.parse::<f64>().unwrap_or(f64::NAN);
    if f.is_nan() {
        return nan();
    }

    let sign = if negative { -1.0 } else { 1.0 };
    Number(f.copysign(sign))
}

// IsNumericLiteralName reports whether name is the canonical string form of a number.
pub fn is_numeric_literal_name(name: &str) -> bool {
    // The intent of numeric names is that
    //     - they are names with text in a numeric form, and that
    //     - setting properties/indexing with them is always equivalent to doing so with the numeric literal 'numLit',
    //         acquired by applying the abstract 'ToNumber' operation on the name's text.
    //
    // The subtlety is in the latter portion, as we cannot reliably say that anything that looks like a numeric literal is a numeric name.
    // In fact, it is the case that the text of the name must be equal to 'ToString(numLit)' for this to hold.
    //
    // Consider the property name '"0xF00D"'. When one indexes with '0xF00D', they are actually indexing with the value of 'ToString(0xF00D)'
    // according to the ECMAScript specification, so it is actually as if the user indexed with the string '"61453"'.
    // Thus, the text of all numeric literals equivalent to '61543' such as '0xF00D', '0xf00D', '0170015', etc. are not valid numeric names
    // because their 'ToString' representation is not equal to their original text.
    // This is motivated by ECMA-262 sections 9.3.1, 9.8.1, 11.1.5, and 11.2.1.
    //
    // Here, we test whether 'ToString(ToNumber(name))' is exactly equal to 'name'.
    // The '+' prefix operator is equivalent here to applying the abstract ToNumber operation.
    // Applying the 'toString()' method on a number gives us the abstract ToString operation on a number.
    //
    // Note that this accepts the values 'Infinity', '-Infinity', and 'NaN', and that this is intentional.
    // This is desired behavior, because when indexing with them as numeric entities, you are indexing
    // with the strings '"Infinity"', '"-Infinity"', and '"NaN"' respectively.
    from_string(name).string() == name
}

fn cut_prefix<'a>(s: &'a str, prefix: &str) -> (&'a str, bool) {
    match s.strip_prefix(prefix) {
        Some(rest) => (rest, true),
        None => (s, false),
    }
}

// Go: strings.TrimFunc(s, isStrWhiteSpace). It decodes bytes rather than `char`s: a JS string value keeps a lone
// surrogate as WTF-8 bytes (stringutil::encode_js_string_rune), where `char` iteration is undefined behavior. Those
// bytes decode as U+FFFD, which is not white space, so trimming stops there, as in Go.
fn trim_str_white_space(s: &str) -> &str {
    let b = s.as_bytes();
    let mut start = 0;
    while start < b.len() {
        let (r, size) = stringutil::decode_rune(&b[start..]);
        if !is_str_white_space(r) {
            break;
        }
        start += size;
    }
    let mut end = b.len();
    while end > start {
        let (r, size) = stringutil::decode_last_rune(&b[start..end]);
        if !is_str_white_space(r) {
            break;
        }
        end -= size;
    }
    // Both cuts sit next to a whole white-space rune, so they fall on char boundaries.
    &s[start..end]
}

fn is_str_white_space(r: stringutil::Rune) -> bool {
    // This is different than stringutil.IsWhiteSpaceLike.

    // https://tc39.es/ecma262/2024/multipage/ecmascript-language-lexical-grammar.html#prod-LineTerminator
    // https://tc39.es/ecma262/2024/multipage/ecmascript-language-lexical-grammar.html#prod-WhiteSpace

    match r {
        // LineTerminator
        0x000A | 0x000D | 0x2028 | 0x2029
        // WhiteSpace
        | 0x0009 | 0x000B | 0x000C | 0xFEFF => return true,
        _ => {}
    }

    // WhiteSpace (unicode.Zs)
    matches!(r, 0x0020 | 0x00A0 | 0x1680 | 0x2000..=0x200A | 0x202F | 0x205F | 0x3000)
}

fn try_parse_int(s: &str) -> Option<Number> {
    let mut s = s;
    let mut i: i64 = 0;
    let mut err = false;
    let mut has_int_result = false;

    if s.len() > 2 {
        let (prefix, rest) = (&s[..2], &s[2..]);
        match prefix {
            "0b" | "0B" => {
                if !is_all_binary_digits(rest) {
                    return Some(nan());
                }
                (i, err) = parse_int(rest, 2);
                has_int_result = true;
            }
            "0o" | "0O" => {
                if !is_all_octal_digits(rest) {
                    return Some(nan());
                }
                (i, err) = parse_int(rest, 8);
                has_int_result = true;
            }
            "0x" | "0X" => {
                if !is_all_hex_digits(rest) {
                    return Some(nan());
                }
                (i, err) = parse_int(rest, 16);
                has_int_result = true;
            }
            _ => {}
        }
    }

    if !has_int_result {
        // StringToNumber does not parse leading zeros as octal.
        s = trim_leading_zeros(s);
        if !is_all_digits(s) {
            return None;
        }
        (i, err) = parse_int(s, 10);
        has_int_result = true;
    }

    if has_int_result && !err {
        return Some(Number(i as f64));
    }

    // Using this to parse large integers.
    let Some(bi) = big::Int::set_string(s, 0) else {
        return Some(nan());
    };

    let f = bi.float64();
    Some(Number(f))
}

// Go's strconv.ParseInt(s, base, 64), reporting only whether it failed.
fn parse_int(s: &str, base: u32) -> (i64, bool) {
    match i64::from_str_radix(s, base) {
        Ok(i) => (i, false),
        Err(_) => (0, true),
    }
}

fn trim_leading_zeros(s: &str) -> &str {
    let mut s = s;
    if s.starts_with('0') {
        s = s.trim_start_matches('0');
        if s.is_empty() {
            return "0";
        }
    }
    s
}

fn is_all_digits(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit())
}

fn is_all_binary_digits(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b'0' | b'1'))
}

fn is_all_octal_digits(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b'0'..=b'7'))
}

fn is_all_hex_digits(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_number_byte(b: u8) -> bool {
    if b.is_ascii_digit() {
        return true;
    }

    if (b'a'..=b'f').contains(&b) {
        return true;
    }

    if (b'A'..=b'F').contains(&b) {
        return true;
    }

    matches!(b, b'.' | b'-' | b'+' | b'x' | b'X' | b'o' | b'O')
}
