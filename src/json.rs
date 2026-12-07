//! JSON helpers: number classification and formatting, and serialization in
//! the same style as Python's `json.dumps(..., ensure_ascii=False)`.

use serde_json::{Number, Value};

/// A JSON number. Integers keep their full precision.
#[derive(Clone, Debug, PartialEq)]
pub enum Num {
    /// Decimal representation, optionally with a leading `-`.
    Int(String),
    Float(f64),
}

impl Num {
    pub fn from_json(n: &Number) -> Num {
        let s = n.to_string();
        if s.contains(['.', 'e', 'E']) {
            Num::Float(s.parse().unwrap_or(f64::NAN))
        } else {
            Num::int(s)
        }
    }

    pub fn int(s: impl Into<String>) -> Num {
        let s = s.into();
        // Normalize "-0"
        if s.starts_with('-') && s[1..].bytes().all(|b| b == b'0') {
            Num::Int("0".to_string())
        } else {
            Num::Int(s)
        }
    }

    pub fn is_negative(&self) -> bool {
        match self {
            Num::Int(s) => s.starts_with('-'),
            // Includes -0.0, which is drawn with a sign.
            Num::Float(f) => f.is_sign_negative(),
        }
    }

    /// Number of decimal digits before the decimal point (at least 1).
    pub fn integer_digits(&self) -> i32 {
        match self {
            Num::Int(s) => s.trim_start_matches('-').len().max(1) as i32,
            Num::Float(f) => {
                let a = f.abs();
                if !a.is_finite() {
                    3
                } else if a < 1.0 {
                    1
                } else {
                    format!("{:.0}", a.trunc()).len() as i32
                }
            }
        }
    }

    /// Scientific notation with `precision` digits after the decimal point,
    /// like Python's `"{:.{precision}e}".format(v)`.
    pub fn format_exp(&self, precision: usize) -> String {
        match self {
            Num::Float(f) => format_exp_f64(*f, precision),
            Num::Int(s) => {
                let f: f64 = s.parse().unwrap_or(f64::INFINITY);
                if f.is_finite() {
                    format_exp_f64(f, precision)
                } else {
                    format_exp_decimal(s, precision)
                }
            }
        }
    }
}

fn format_exponent(mantissa: &str, exp: i64) -> String {
    format!(
        "{mantissa}e{}{:02}",
        if exp < 0 { '-' } else { '+' },
        exp.abs()
    )
}

fn format_exp_f64(f: f64, precision: usize) -> String {
    if !f.is_finite() {
        return format!("{f}");
    }
    let s = format!("{f:.precision$e}");
    let (mantissa, exp) = s.split_once('e').unwrap();
    format_exponent(mantissa, exp.parse().unwrap())
}

/// Scientific notation for an arbitrarily large integer, rounding half to even.
fn format_exp_decimal(s: &str, precision: usize) -> String {
    let (sign, digits) = match s.strip_prefix('-') {
        Some(d) => ("-", d),
        None => ("", s),
    };
    let mut exp = digits.len() as i64 - 1;
    let n = precision + 1;
    let mut kept: Vec<u8> = digits.bytes().take(n).collect();
    kept.resize(n, b'0');
    if digits.len() > n {
        let rest = &digits.as_bytes()[n..];
        let round_up = match rest[0] {
            b'6'..=b'9' => true,
            b'5' => rest[1..].iter().any(|&d| d != b'0') || (kept[n - 1] - b'0') % 2 == 1,
            _ => false,
        };
        if round_up {
            let mut i = n;
            loop {
                if i == 0 {
                    kept.insert(0, b'1');
                    kept.pop();
                    exp += 1;
                    break;
                }
                i -= 1;
                if kept[i] == b'9' {
                    kept[i] = b'0';
                } else {
                    kept[i] += 1;
                    break;
                }
            }
        }
    }
    let kept = String::from_utf8(kept).unwrap();
    let mantissa = if precision == 0 {
        kept
    } else {
        format!("{}.{}", &kept[..1], &kept[1..])
    };
    format_exponent(&format!("{sign}{mantissa}"), exp)
}

/// Python's `repr(float)`.
pub fn python_float_repr(f: f64) -> String {
    if f.is_nan() {
        return "NaN".to_string();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    let s = format!("{f:e}");
    let (mantissa, exp) = s.split_once('e').unwrap();
    let exp: i64 = exp.parse().unwrap();
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(m) => ("-", m),
        None => ("", mantissa),
    };
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let decpt = exp + 1;
    let body = if decpt <= -4 || decpt > 16 {
        let mant = if digits.len() > 1 {
            format!("{}.{}", &digits[..1], &digits[1..])
        } else {
            digits
        };
        format_exponent(&mant, exp)
    } else if decpt <= 0 {
        format!("0.{}{}", "0".repeat((-decpt) as usize), digits)
    } else if decpt as usize >= digits.len() {
        format!("{}{}.0", digits, "0".repeat(decpt as usize - digits.len()))
    } else {
        format!(
            "{}.{}",
            &digits[..decpt as usize],
            &digits[decpt as usize..]
        )
    };
    format!("{sign}{body}")
}

/// A JSON string literal, escaped like Python's `json.dumps(s, ensure_ascii=False)`.
pub fn dumps_str(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}

/// Serialize like Python's `json.dumps(v, ensure_ascii=False)`.
pub fn dumps(v: &Value) -> String {
    let mut out = String::new();
    dumps_into(v, &mut out);
    out
}

fn dumps_into(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => match Num::from_json(n) {
            Num::Int(s) => out.push_str(&s),
            Num::Float(f) => out.push_str(&python_float_repr(f)),
        },
        Value::String(s) => out.push_str(&dumps_str(s)),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                dumps_into(x, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (k, x)) in o.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&dumps_str(k));
                out.push_str(": ");
                dumps_into(x, out);
            }
            out.push('}');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_repr() {
        for (f, s) in [
            (1.0, "1.0"),
            (-0.0, "-0.0"),
            (123.456, "123.456"),
            (1e16, "1e+16"),
            (1e15, "1000000000000000.0"),
            (0.0001, "0.0001"),
            (1.5e-5, "1.5e-05"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
        ] {
            assert_eq!(python_float_repr(f), s);
        }
    }

    #[test]
    fn exp() {
        assert_eq!(Num::Float(1e7).format_exp(1), "1.0e+07");
        assert_eq!(Num::Float(-1.5e-7).format_exp(2), "-1.50e-07");
        assert_eq!(format_exp_decimal("12345", 2), "1.23e+04");
        assert_eq!(format_exp_decimal("12350", 2), "1.24e+04");
        assert_eq!(format_exp_decimal("12250", 2), "1.22e+04");
        assert_eq!(format_exp_decimal("12251", 2), "1.23e+04");
        assert_eq!(format_exp_decimal("-99999", 2), "-1.00e+05");
        assert_eq!(format_exp_decimal("7", 0), "7e+00");
    }

    #[test]
    fn dumps_python_style() {
        let v: Value = serde_json::from_str(r#"{"b": [1, 2.5, "x\n"], "a": null}"#).unwrap();
        assert_eq!(dumps(&v), r#"{"b": [1, 2.5, "x\n"], "a": null}"#);
    }
}
