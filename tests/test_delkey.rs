//! Tests for `delkey` from the prelude, run with jq, jaq and gojq.

mod common;

use serde_json::Value;

use common::*;
use tjex::jq::PRELUDE;

/// (input, key, expected output).
const CASES: &[(&str, &str, &str)] = &[
    // The remaining keys keep their order, wherever the removed key was.
    (r#"{"c":1,"a":2,"b":3}"#, r#""c""#, r#"{"a":2,"b":3}"#),
    (r#"{"c":1,"a":2,"b":3}"#, r#""a""#, r#"{"c":1,"b":3}"#),
    (r#"{"c":1,"a":2,"b":3}"#, r#""b""#, r#"{"c":1,"a":2}"#),
    (
        r#"{"d":1,"c":2,"b":3,"a":4,"e":5}"#,
        r#""d""#,
        r#"{"c":2,"b":3,"a":4,"e":5}"#,
    ),
    // Keys that need quoting.
    (r#"{"a b":1,"x":2}"#, r#""a b""#, r#"{"x":2}"#),
    // A missing key leaves the object unchanged.
    (r#"{"b":1,"a":2}"#, r#""z""#, r#"{"b":1,"a":2}"#),
    (r#"{}"#, r#""a""#, r#"{}"#),
    // Arrays: the element at the index is removed. Out-of-range indices and
    // null inputs are not tested: like del, they are no-ops in jq but errors
    // in jaq.
    (r#"[1,2,3]"#, "1", r#"[1,3]"#),
    (r#"[1,2,3]"#, "0", r#"[2,3]"#),
];

fn check(program: &str) {
    if !program_available(program) {
        println!("Skipping: {program} is not installed");
        return;
    }
    for (input, key, expected) in CASES {
        let out = run_program(program, &format!("{PRELUDE}delkey({key})"), input);
        assert!(out.success, "{program} on {input}: {}", out.stderr);
        let actual: Value = serde_json::from_str(&out.stdout).unwrap();
        let expected: Value = serde_json::from_str(expected).unwrap();
        // gojq sorts object keys, so compare key order only for jq and jaq.
        if program == "gojq" {
            assert_eq!(actual, expected, "{program} on {input} with {key}");
        } else {
            assert_eq!(
                actual.to_string(),
                expected.to_string(),
                "{program} on {input} with {key}"
            );
        }
    }
}

#[test]
fn delkey_jq() {
    check("jq");
}

#[test]
fn delkey_jaq() {
    check("jaq");
}

#[test]
fn delkey_gojq() {
    check("gojq");
}
