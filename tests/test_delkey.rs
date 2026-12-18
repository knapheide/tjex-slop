//! Tests for `delkey` from the prelude, run with jq, jaq and gojq.

mod common;

use serde_json::Value;

use common::*;
use tjex::jq::PRELUDE;

/// (input, filter, expected output).
const CASES: &[(&str, &str, &str)] = &[
    // The remaining keys keep their order, wherever the removed key was.
    (
        r#"{"c":1,"a":2,"b":3}"#,
        r#"delkey("c")"#,
        r#"{"a":2,"b":3}"#,
    ),
    (
        r#"{"c":1,"a":2,"b":3}"#,
        r#"delkey("a")"#,
        r#"{"c":1,"b":3}"#,
    ),
    (
        r#"{"c":1,"a":2,"b":3}"#,
        r#"delkey("b")"#,
        r#"{"c":1,"a":2}"#,
    ),
    (
        r#"{"d":1,"c":2,"b":3,"a":4,"e":5}"#,
        r#"delkey("d")"#,
        r#"{"c":2,"b":3,"a":4,"e":5}"#,
    ),
    // Keys that need quoting.
    (r#"{"a b":1,"x":2}"#, r#"delkey("a b")"#, r#"{"x":2}"#),
    // A missing key leaves the object unchanged.
    (r#"{"b":1,"a":2}"#, r#"delkey("z")"#, r#"{"b":1,"a":2}"#),
    (r#"{}"#, r#"delkey("a")"#, r#"{}"#),
    // Arrays: the element at the index is removed.
    (r#"[1,2,3]"#, "delkey(1)", r#"[1,3]"#),
    (r#"[1,2,3]"#, "delkey(0)", r#"[2,3]"#),
    (r#"[1,2,3]"#, "delkey(-1)", r#"[1,2]"#),
    // Out-of-range indices leave the array unchanged (jaq's del errors).
    (r#"[1,2,3]"#, "delkey(3)", r#"[1,2,3]"#),
    (r#"[1,2,3]"#, "delkey(-4)", r#"[1,2,3]"#),
    (r#"[]"#, "delkey(0)", r#"[]"#),
    // null stays null (jaq's del errors).
    (r#"null"#, r#"delkey("a")"#, r#"null"#),
    (r#"null"#, "delkey(0)", r#"null"#),
    // Deleting a column, as delete_col does: rows that are null or too short
    // to have the column are kept as they are.
    (
        r#"[{"b":1,"a":2},null]"#,
        r#"map_values(delkey("b"))"#,
        r#"[{"a":2},null]"#,
    ),
    (r#"[[1,2],[3]]"#, "map_values(delkey(1))", r#"[[1],[3]]"#),
];

fn check(program: &str) {
    if !program_available(program) {
        println!("Skipping: {program} is not installed");
        return;
    }
    for (input, filter, expected) in CASES {
        let out = run_program(program, &format!("{PRELUDE}{filter}"), input);
        assert!(out.success, "{program} on {input}: {}", out.stderr);
        let actual: Value = serde_json::from_str(&out.stdout).unwrap();
        let expected: Value = serde_json::from_str(expected).unwrap();
        // gojq sorts object keys, so compare key order only for jq and jaq.
        if program == "gojq" {
            assert_eq!(actual, expected, "{program}: {input} | {filter}");
        } else {
            assert_eq!(
                actual.to_string(),
                expected.to_string(),
                "{program}: {input} | {filter}"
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
