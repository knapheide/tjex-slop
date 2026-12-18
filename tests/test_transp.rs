//! Tests for `transp` from the prelude, run with jq, jaq and gojq.

mod common;

use serde_json::Value;

use common::*;
use tjex::jq::PRELUDE;

/// (input, expected output). Together these cover every combination of the
/// input's container type and its rows' container types (arrays, objects,
/// both, neither), and so every combination of the result's outer and inner
/// types.
const CASES: &[(&str, &str)] = &[
    // Array of arrays -> array of arrays; missing cells become null.
    (r#"[[1,2],[3,4]]"#, r#"[[1,3],[2,4]]"#),
    (r#"[[1,2],[3,4,5]]"#, r#"[[1,3],[2,4],[null,5]]"#),
    (r#"[[1],[]]"#, r#"[[1,null]]"#),
    // Array of objects -> object of arrays.
    (
        r#"[{"a":1,"b":2},{"a":3,"c":4}]"#,
        r#"{"a":[1,3],"b":[2,null],"c":[null,4]}"#,
    ),
    // Object of arrays -> array of objects; missing cells are omitted.
    (r#"{"x":[1,2],"y":[3]}"#, r#"[{"x":1,"y":3},{"x":2}]"#),
    // Object of objects -> object of objects.
    (
        r#"{"x":{"a":1},"y":{"a":2,"b":3}}"#,
        r#"{"a":{"x":1,"y":2},"b":{"y":3}}"#,
    ),
    // Rows of both kinds -> object (indices become strings).
    (r#"[[7],{"a":1}]"#, r#"{"0":[7,null],"a":[null,1]}"#),
    (r#"{"x":[7],"y":{"a":1}}"#, r#"{"0":{"x":7},"a":{"y":1}}"#),
    // Scalar rows: null in array results, omitted in object results.
    (r#"[{"a":1},5]"#, r#"{"a":[1,null]}"#),
    (r#"[[1],"s"]"#, r#"[[1,null]]"#),
    (r#"{"x":{"a":1},"y":5}"#, r#"{"a":{"x":1}}"#),
    (r#"{"x":[1],"y":5}"#, r#"[{"x":1}]"#),
    // No columns: an empty container of the input's type.
    (r#"[1,2]"#, r#"[]"#),
    (r#"{"a":1}"#, r#"{}"#),
    (r#"[[],{}]"#, r#"[]"#),
    (r#"[]"#, r#"[]"#),
    (r#"{}"#, r#"{}"#),
    // Scalars are returned unchanged.
    (r#"5"#, r#"5"#),
    (r#""s""#, r#""s""#),
    (r#"null"#, r#"null"#),
    // Nested containers are cell values, not transposed themselves.
    (r#"[{"a":[1,2]},{"a":{"b":3}}]"#, r#"{"a":[[1,2],{"b":3}]}"#),
    // Columns keep the order in which their keys first appear.
    (r#"[{"b":1},{"a":2,"b":3}]"#, r#"{"b":[1,3],"a":[null,2]}"#),
];

/// `v` with all object keys sorted.
fn sorted(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        Value::Object(o) => {
            let mut entries: Vec<_> = o.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(k, x)| (k.clone(), sorted(x)))
                    .collect(),
            )
        }
        _ => v.clone(),
    }
}

fn check(program: &str) {
    if !program_available(program) {
        println!("Skipping: {program} is not installed");
        return;
    }
    for (input, expected) in CASES {
        let out = run_program(program, &format!("{PRELUDE}transp"), input);
        assert!(out.success, "{program} on {input}: {}", out.stderr);
        let actual: Value = serde_json::from_str(&out.stdout).unwrap();
        let expected: Value = serde_json::from_str(expected).unwrap();
        // gojq sorts object keys, so compare key order only for jq and jaq.
        if program == "gojq" {
            assert_eq!(sorted(&actual), sorted(&expected), "{program} on {input}");
        } else {
            assert_eq!(
                actual.to_string(),
                expected.to_string(),
                "{program} on {input}"
            );
        }
    }
}

#[test]
fn transp_jq() {
    check("jq");
}

#[test]
fn transp_jaq() {
    check("jaq");
}

#[test]
fn transp_gojq() {
    check("gojq");
}
