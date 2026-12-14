//! Shared helpers for the property-based tests.
#![allow(dead_code)]

use std::collections::HashSet;
use std::io::Write;
use std::process::{Command, Stdio};

use proptest::prelude::*;
use serde_json::{Map, Number, Value};

use tjex::json::Num;

/// Remove duplicates, keeping the first occurrence.
pub fn dedup<T: Clone + Eq + std::hash::Hash>(v: Vec<T>) -> Vec<T> {
    let mut seen = HashSet::new();
    v.into_iter().filter(|x| seen.insert(x.clone())).collect()
}

/// A JSON number from its textual representation.
pub fn number(s: &str) -> Value {
    Value::Number(serde_json::from_str::<Number>(s).unwrap())
}

/// Decimal digit strings, including ones far beyond the range of u64.
pub fn arb_int_string() -> impl Strategy<Value = String> {
    prop_oneof![
        any::<i64>().prop_map(|i| i.to_string()),
        (any::<bool>(), "[1-9][0-9]{0,60}")
            .prop_map(|(neg, d)| { if neg { format!("-{d}") } else { d } }),
        Just("-0".to_string()),
    ]
}

pub fn arb_finite_f64() -> impl Strategy<Value = f64> {
    prop_oneof![
        any::<f64>().prop_filter("finite", |f| f.is_finite()),
        -1e6f64..1e6,
        -1.0f64..1.0,
        Just(0.0),
        Just(-0.0),
    ]
}

pub fn arb_number() -> impl Strategy<Value = Value> {
    prop_oneof![
        arb_int_string().prop_map(|s| number(&s)),
        // `{:?}` always yields a representation with a `.` or an exponent.
        arb_finite_f64().prop_map(|f| number(&format!("{f:?}"))),
    ]
}

/// Strings mixing plain ASCII, characters that need escaping and other unicode.
pub fn arb_string() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => "[a-z_]{0,6}",
        1 => "[ -~]{0,6}",
        1 => "[\\x00-\\x1f\"\\\\é€😀 ]{0,4}",
        1 => "\\PC{0,6}",
    ]
}

/// Object keys, drawn from a small pool so that rows share columns.
pub fn arb_key() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => "[a-d]",
        1 => "[0-9]{1,2}",
        1 => arb_string(),
    ]
}

pub fn arb_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        arb_number(),
        arb_string().prop_map(Value::String),
    ];
    leaf.prop_recursive(4, 48, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::vec((arb_key(), inner), 0..6)
                .prop_map(|kv| Value::Object(kv.into_iter().collect::<Map<_, _>>())),
        ]
    })
}

/// A value with numbers replaced by [`Num`], so that equal numbers with
/// different textual representations (`1e2` vs `100.0`) compare equal.
#[derive(Debug, PartialEq)]
pub enum Norm {
    Null,
    Bool(bool),
    Num(Num),
    Str(String),
    Array(Vec<Norm>),
    Object(Vec<(String, Norm)>),
}

pub fn normalize(v: &Value) -> Norm {
    match v {
        Value::Null => Norm::Null,
        Value::Bool(b) => Norm::Bool(*b),
        Value::Number(n) => Norm::Num(Num::from_json(n)),
        Value::String(s) => Norm::Str(s.clone()),
        Value::Array(a) => Norm::Array(a.iter().map(normalize).collect()),
        Value::Object(o) => {
            Norm::Object(o.iter().map(|(k, x)| (k.clone(), normalize(x))).collect())
        }
    }
}

pub fn jq_available() -> bool {
    program_available("jq")
}

/// Whether `program` (jq, jaq or gojq) is installed. Panics if not and
/// `TJEX_REQUIRE_ALL_JQS` is set.
pub fn program_available(program: &str) -> bool {
    let ok = Command::new(program)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok && std::env::var_os("TJEX_REQUIRE_ALL_JQS").is_some() {
        panic!("{program} is not installed");
    }
    ok
}

/// Output of a jq run.
#[derive(Debug, PartialEq)]
pub struct JqOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Run `jq -c filter` on `input`.
pub fn run_jq(filter: &str, input: &str) -> JqOutput {
    run_program("jq", filter, input)
}

/// Run `<program> -c filter` on `input`.
pub fn run_program(program: &str, filter: &str, input: &str) -> JqOutput {
    let mut child = Command::new(program)
        .args(["-c", filter])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // jq may exit early on a syntax error, so a broken pipe is fine here.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let out = child.wait_with_output().unwrap();
    JqOutput {
        success: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}
