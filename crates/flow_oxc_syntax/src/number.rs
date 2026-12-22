// @lint-ignore-every LICENSELINT
use flow_oxc_allocator::CloneIn;
use flow_oxc_allocator::Dummy;
use flow_oxc_ast_macros::ast;
use flow_oxc_span::ContentEq;

#[ast]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[generate_derive(CloneIn, Dummy, ContentEq)]
pub enum NumberBase {
    Float = 0,
    Decimal = 1,
    Binary = 2,
    Octal = 3,
    Hex = 4,
}

impl NumberBase {
    pub fn is_base_10(self) -> bool {
        matches!(self, Self::Float | Self::Decimal)
    }
}

#[ast]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[generate_derive(CloneIn, Dummy, ContentEq)]
pub enum BigintBase {
    Decimal = 0,
    Binary = 1,
    Octal = 2,
    Hex = 3,
}

impl BigintBase {
    pub fn is_base_10(self) -> bool {
        self == Self::Decimal
    }
}

/// <https://tc39.es/ecma262/#sec-numeric-types-number-tostring>
#[cfg(feature = "to_js_string")]
pub trait ToJsString {
    fn to_js_string(&self) -> String;
}

#[cfg(feature = "to_js_string")]
impl ToJsString for f64 {
    fn to_js_string(&self) -> String {
        let value = *self;
        if value.is_nan() {
            return "NaN".to_owned();
        }
        if value == 0.0 {
            return "0".to_owned();
        }
        if value.is_infinite() {
            return if value.is_sign_negative() {
                "-Infinity".to_owned()
            } else {
                "Infinity".to_owned()
            };
        }
        let neg = value.is_sign_negative();
        let mut buf = zmij::Buffer::new();
        let s = buf.format_finite(value.abs());

        let (mantissa, explicit_exp) = match s.split_once('e') {
            Some((m, e)) => (
                m,
                e.parse::<i32>().expect("zmij exponent should be valid i32"),
            ),
            None => (s, 0),
        };
        let mut digits = Vec::with_capacity(24);
        let mut dot_pos: Option<usize> = None;
        for b in mantissa.bytes() {
            if b == b'.' {
                dot_pos = Some(digits.len());
            } else {
                digits.push(b);
            }
        }
        let int_len = dot_pos.unwrap_or(digits.len()) as i32;
        let leading_zeros = digits.iter().take_while(|&&b| b == b'0').count();
        digits.drain(..leading_zeros);
        while digits.last() == Some(&b'0') {
            digits.pop();
        }
        let k = digits.len() as i32;
        let n = int_len - (leading_zeros as i32) + explicit_exp;

        let mut out = String::with_capacity(25);
        if neg {
            out.push('-');
        }
        if k <= n && n <= 21 {
            for &d in &digits {
                out.push(d as char);
            }
            for _ in 0..(n - k) {
                out.push('0');
            }
        } else if 0 < n && n <= 21 {
            let split = n as usize;
            for &d in &digits[..split] {
                out.push(d as char);
            }
            out.push('.');
            for &d in &digits[split..] {
                out.push(d as char);
            }
        } else if -6 < n && n <= 0 {
            out.push_str("0.");
            for _ in 0..(-n) {
                out.push('0');
            }
            for &d in &digits {
                out.push(d as char);
            }
        } else {
            out.push(digits[0] as char);
            if k > 1 {
                out.push('.');
                for &d in &digits[1..] {
                    out.push(d as char);
                }
            }
            out.push('e');
            let e = n - 1;
            if e >= 0 {
                out.push('+');
            }
            out.push_str(&e.to_string());
        }
        out
    }
}
