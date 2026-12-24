// @lint-ignore-every LICENSELINT
use itoa::Buffer as ItoaBuffer;

use super::ESTree;
use super::Serializer;

fn format_ecma_finite(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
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

/// [`ESTree`] implementation for `bool`.
impl ESTree for bool {
    fn serialize<S: Serializer>(&self, mut serializer: S) {
        serializer
            .buffer_mut()
            .print_str(if *self { "true" } else { "false" });
    }
}

/// [`ESTree`] implementation for `f64`.
impl ESTree for f64 {
    fn serialize<S: Serializer>(&self, mut serializer: S) {
        if self.is_finite() {
            let s = format_ecma_finite(*self);
            serializer.buffer_mut().print_str(&s);
        } else if self.is_nan() {
            // Serialize `NAN` as `null`
            // TODO: Throw an error? Use a sentinel value?
            serializer.buffer_mut().print_str("null");
        } else if *self == f64::INFINITY {
            // Serialize `INFINITY` as `1e+400. `JSON.parse` deserializes this as `Infinity`.
            serializer.buffer_mut().print_str("1e+400");
        } else {
            // Serialize `-INFINITY` as `-1e+400`. `JSON.parse` deserializes this as `-Infinity`.
            serializer.buffer_mut().print_str("-1e+400");
        }
    }
}

/// [`ESTree`] implementations for integer types.
macro_rules! impl_integer {
    ($ty:ident) => {
        impl ESTree for $ty {
            fn serialize<S: Serializer>(&self, mut serializer: S) {
                let mut buffer = ItoaBuffer::new();
                let s = buffer.format(*self);
                serializer.buffer_mut().print_str(s);
            }
        }
    };
}

impl_integer!(u8);
impl_integer!(u16);
impl_integer!(u32);
impl_integer!(u64);
impl_integer!(u128);
impl_integer!(usize);
impl_integer!(i8);
impl_integer!(i16);
impl_integer!(i32);
impl_integer!(i64);
impl_integer!(i128);
impl_integer!(isize);

/// [`ESTree`] implementation for `()`.
impl ESTree for () {
    fn serialize<S: Serializer>(&self, mut serializer: S) {
        serializer.buffer_mut().print_str("null");
    }
}

#[cfg(test)]
mod tests {
    use super::super::CompactSerializer;
    use super::*;

    fn run_test<T: ESTree>(cases: &[(T, &str)]) {
        for (input, output) in cases {
            let mut serializer = CompactSerializer::default();
            input.serialize(&mut serializer);
            let s = serializer.into_string();
            assert_eq!(&s, output);
        }
    }

    #[test]
    fn serialize_bool() {
        run_test(&[(true, "true"), (false, "false")]);
    }

    #[test]
    fn serialize_f64() {
        run_test(&[
            (0.0, "0"),
            (1.0, "1"),
            (123_456.0, "123456"),
            (0.12345, "0.12345"),
            (123.45, "123.45"),
            (f64::MIN, "-1.7976931348623157e+308"),
            (f64::MAX, "1.7976931348623157e+308"),
            (f64::INFINITY, "1e+400"),
            (-f64::INFINITY, "-1e+400"),
        ]);
    }

    #[test]
    fn serialize_u8() {
        run_test(&[(0, "0"), (1, "1"), (123, "123"), (u8::MAX, "255")]);
    }

    #[test]
    fn serialize_u16() {
        run_test(&[(0, "0"), (1, "1"), (12_345, "12345"), (u16::MAX, "65535")]);
    }

    #[test]
    fn serialize_u32() {
        run_test(&[
            (0, "0"),
            (1, "1"),
            (123_456, "123456"),
            (u32::MAX, "4294967295"),
        ]);
    }

    #[test]
    fn serialize_u64() {
        run_test(&[
            (0, "0"),
            (1, "1"),
            (123_456, "123456"),
            (u64::MAX, "18446744073709551615"),
        ]);
    }

    #[test]
    fn serialize_u128() {
        run_test(&[
            (0, "0"),
            (1, "1"),
            (123_456, "123456"),
            (u128::MAX, "340282366920938463463374607431768211455"),
        ]);
    }

    #[test]
    fn serialize_usize() {
        run_test(&[
            (0, "0"),
            (1, "1"),
            (123_456, "123456"),
            (u32::MAX as usize, "4294967295"),
        ]);
    }

    #[test]
    fn serialize_i8() {
        run_test(&[
            (0, "0"),
            (1, "1"),
            (-1, "-1"),
            (123, "123"),
            (i8::MIN, "-128"),
            (i8::MAX, "127"),
        ]);
    }

    #[test]
    fn serialize_i16() {
        run_test(&[
            (0, "0"),
            (1, "1"),
            (-1, "-1"),
            (12_345, "12345"),
            (i16::MIN, "-32768"),
            (i16::MAX, "32767"),
        ]);
    }

    #[test]
    fn serialize_i32() {
        run_test(&[
            (0, "0"),
            (1, "1"),
            (-1, "-1"),
            (123_456, "123456"),
            (i32::MIN, "-2147483648"),
            (i32::MAX, "2147483647"),
        ]);
    }

    #[test]
    fn serialize_i64() {
        run_test(&[
            (0, "0"),
            (1, "1"),
            (-1, "-1"),
            (123_456, "123456"),
            (i64::MIN, "-9223372036854775808"),
            (i64::MAX, "9223372036854775807"),
        ]);
    }

    #[test]
    fn serialize_i128() {
        run_test(&[
            (0, "0"),
            (1, "1"),
            (-1, "-1"),
            (123_456, "123456"),
            (i128::MIN, "-170141183460469231731687303715884105728"),
            (i128::MAX, "170141183460469231731687303715884105727"),
        ]);
    }

    #[test]
    fn serialize_isize() {
        run_test(&[
            (0, "0"),
            (1, "1"),
            (-1, "-1"),
            (123_456, "123456"),
            (i32::MIN as isize, "-2147483648"),
            (i32::MAX as isize, "2147483647"),
        ]);
    }

    #[test]
    fn serialize_unit() {
        run_test(&[((), "null")]);
    }
}
